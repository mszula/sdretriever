//! VOR beacons and ILS localizers (108–117.975 MHz) from a narrow capture of 10–20 s. Both are AM on one carrier.
//! A VOR adds a 30 Hz tone whose phase depends on where you are (the "variable" signal) and a 9960 Hz subcarrier
//! frequency-modulated ±480 Hz by a 30 Hz "reference"; the variable lags the reference by the radial, the
//! magnetic bearing from the beacon to the receiver (ICAO Annex 10; a Doppler VOR swaps which one is AM and turns
//! the other way round, so a receiver reads it the same). A localizer adds 90 and 150 Hz instead, equal on the
//! runway's centreline. Both send their name in Morse at 1020 Hz every 10 s or so.
//!
//! Everything works on the whole capture with zero-phase filters and single-bin DFTs, so the two 30 Hz phases
//! come off the same time axis with no filter delay to balance.
//!
//! Three more kinds of beacon are AM on one carrier too, and are read from the same capture (ICAO Annex 10, volume I):
//! the glide path of an ILS (329–335 MHz), with 90 and 150 Hz as strong as each other on the slope down to the runway; the
//! markers under an approach (75 MHz), which key 400, 1300 or 3000 Hz by how far the runway is; and the non-directional
//! beacons (NDB, 190–535 kHz), which only key their name in Morse at 1020 or 400 Hz.

use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use serde::Serialize;

use crate::filter::{convolve_same, lowpass};
use crate::fm::Mixer;

const SUBCARRIER_HZ: f64 = 9960.0;
const IDENT_HZ: f64 = 1020.0;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// "vor", "ils" (a localizer), "gs" (a glide path), "outer", "middle", "inner" (markers) or "ndb"; None when the
    /// carrier has the tones of none.
    pub kind: Option<&'static str>,
    /// The carrier, Hz from the capture's centre.
    pub carrier_offset_hz: f64,
    /// Carrier over the noise around it, dB.
    pub cnr_db: f32,
    /// The Morse name heard most often, and every reading of it.
    pub ident: Option<String>,
    pub idents: Vec<String>,
    /// VOR: magnetic bearing from the beacon to here, degrees, and how much it wandered between seconds.
    pub radial_deg: Option<f64>,
    pub radial_spread_deg: Option<f64>,
    /// Depths of modulation (0–1): the 30 Hz AM, the 9960 Hz subcarrier; the reference's FM deviation, Hz.
    pub var_depth: f32,
    pub sub_depth: f32,
    pub ref_deviation_hz: f32,
    /// Localizer and glide path: depths of 90 and 150 Hz and their difference (positive: 90 Hz louder, left of the course
    /// for an approaching aircraft, or above the glide path).
    pub loc90: f32,
    pub loc150: f32,
    pub ddm: Option<f32>,
    pub ident_depth: f32,
    pub seconds: f64,
}

/// Single-bin DFT of a real signal at `f` Hz, `t0` seconds for sample 0, samples `1/rate` apart.
fn tone(x: &[f32], rate: f64, f: f64, t0: f64) -> Complex32 {
    let w = 2.0 * std::f64::consts::PI * f / rate;
    let (mut re, mut im) = (0f64, 0f64);
    let ph0 = 2.0 * std::f64::consts::PI * f * t0;
    for (n, &v) in x.iter().enumerate() {
        let ph = w * n as f64 + ph0;
        re += v as f64 * ph.cos();
        im -= v as f64 * ph.sin();
    }
    Complex32::new(re as f32, im as f32)
}

/// Lines in the capture that could be a beacon's carrier, best first: a VOR's subcarrier sidebands (±9960 Hz) or a
/// localizer's (±90 and ±150 Hz) count for more than strength, since interference often brings stronger bare
/// lines (a comb of a switching supply, say). Each with its offset, Hz, and carrier-to-noise ratio, dB.
fn carriers(iq: &[Complex32], fs: f64) -> Vec<(f64, f32)> {
    let n = 16_384.min(iq.len().next_power_of_two() / 2).max(256);
    if iq.len() < n {
        return Vec::new();
    }
    let fft = FftPlanner::new().plan_fft_forward(n);
    let mut acc = vec![0f32; n];
    let segments = (iq.len() / n).min(40);
    let step = iq.len() / segments.max(1);
    let win: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect();
    for s in 0..segments {
        let mut b: Vec<Complex32> = iq[s * step..s * step + n].iter().zip(&win).map(|(v, w)| v * w).collect();
        fft.process(&mut b);
        for (a, v) in acc.iter_mut().zip(&b) {
            *a += v.norm_sqr();
        }
    }
    let signed = |k: usize| if k < n / 2 { k as f64 } else { k as f64 - n as f64 };
    let mut sorted: Vec<f32> = acc.clone();
    sorted.sort_by(f32::total_cmp);
    let noise = sorted[n / 2].max(1e-20);
    let res = fs / n as f64;
    let at = |k: usize, hz: f64| ((k as f64 + hz / res).round() as i64).rem_euclid(n as i64) as usize;
    // power within `half` Hz of `hz` from bin k, over the noise floor of as many bins
    let band = |k: usize, hz: f64, half: f64| {
        let h = (half / res).ceil() as i64;
        let c = at(k, hz) as i64;
        let p: f32 = (-h..=h).map(|i| acc[(c + i).rem_euclid(n as i64) as usize]).sum();
        p / (noise * (2 * h + 1) as f32)
    };
    // local maxima 12 dB over the floor, away from the decimation filter's skirts
    let mut peaks: Vec<usize> = (0..n)
        .filter(|&k| signed(k).abs() < 0.45 * n as f64)
        .filter(|&k| acc[k] > 16.0 * noise && acc[k] >= acc[(k + n - 1) % n] && acc[k] >= acc[(k + 1) % n])
        .collect();
    peaks.sort_by(|&a, &b| acc[b].total_cmp(&acc[a]));
    peaks.truncate(12);
    let mut scored: Vec<(f32, usize)> = peaks
        .iter()
        .map(|&k| {
            let vor = (band(k, SUBCARRIER_HZ, 600.0) + band(k, -SUBCARRIER_HZ, 600.0)) / 2.0;
            let ils = (band(k, 90.0, res) + band(k, -90.0, res) + band(k, 150.0, res) + band(k, -150.0, res)) / 4.0;
            (vor.max(ils), k)
        })
        .collect();
    // navigation sidebands first (2× over the floor is plenty for these wide bands), then by strength
    scored.sort_by(|a, b| (b.0 > 2.0).cmp(&(a.0 > 2.0)).then(acc[b.1].total_cmp(&acc[a.1])));
    scored
        .into_iter()
        .map(|(_, k)| {
            let (l, c, r) = (acc[(k + n - 1) % n].max(1e-20).ln(), acc[k].max(1e-20).ln(), acc[(k + 1) % n].max(1e-20).ln());
            let frac = 0.5 * (l - r) / (l - 2.0 * c + r);
            let bin = signed(k) + if frac.is_finite() { frac as f64 } else { 0.0 };
            // the window spreads a line over ~1.5 bins
            (bin * res, 10.0 * (acc[k] * 1.5 / noise).log10())
        })
        .collect()
}

/// Which kind of beacon may be on a frequency: each has a band of its own everywhere in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Service {
    /// VOR and localizers.
    Vhf,
    GlidePath,
    Marker,
    Ndb,
}

impl Service {
    pub fn at(hz: f64) -> Option<Service> {
        match hz / 1e6 {
            107.9..=118.1 => Some(Service::Vhf),
            328.9..=335.3 => Some(Service::GlidePath),
            74.9..=75.1 => Some(Service::Marker),
            0.19..=0.535 => Some(Service::Ndb),
            _ => None,
        }
    }
}

/// Looks for a beacon of `service` in `iq` (at `fs`, some 20 s) no farther than `reach_hz` from `near_hz`.
pub fn report_of(service: Service, iq: &[Complex32], fs: f64, near_hz: f64, reach_hz: f64) -> Option<Report> {
    if service == Service::Vhf {
        return report(iq, fs);
    }
    let all = carriers(iq, fs);
    // a line beside a stronger one is a sideband of it
    let own = |off: f64, cnr: f32| !all.iter().any(|(o, c)| *c > cnr && (o - off).abs() < 4e3);
    let lines = all.iter().filter(|(off, cnr)| *cnr >= 12.0 && (off - near_hz).abs() <= reach_hz && own(*off, *cnr));
    lines.take(3).find_map(|&(off, cnr_db)| {
        let (m, rate, _) = demodulated(iq, fs, off)?;
        let mut r = Report { carrier_offset_hz: off, cnr_db, seconds: m.len() as f64 / rate, ..Default::default() };
        match service {
            Service::Vhf => {}
            Service::GlidePath => {
                (r.loc90, r.loc150) = (depth_near(&m, rate, 90.0), depth_near(&m, rate, 150.0));
                // 40 % each on the slope, and 80 % together everywhere
                if (0.5..1.1).contains(&(r.loc90 + r.loc150)) && r.loc90.min(r.loc150) > 0.04 {
                    r.kind = Some("gs");
                    r.ddm = Some(r.loc90 - r.loc150);
                }
            }
            Service::Marker => {
                // keyed at 95 % for half of the time or more
                let depths = [("outer", 400.0), ("middle", 1300.0), ("inner", 3000.0)].map(|(kind, hz)| (kind, depth_near(&m, rate, hz)));
                let (kind, most) = depths.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
                if most > 0.3 && depths.iter().filter(|d| d.1 > most / 4.0).count() == 1 {
                    r.kind = Some(kind);
                }
            }
            Service::Ndb => {
                for tone in [IDENT_HZ, 400.0] {
                    let (idents, depth) = morse_ident(&m, rate, tone);
                    if let Some(name) = most_common(&idents).filter(|_| depth > 0.3) {
                        (r.kind, r.ident, r.ident_depth, r.idents) = (Some("ndb"), Some(name), depth, idents);
                        break;
                    }
                }
            }
        }
        r.kind.map(|_| r)
    })
}

/// The depth of a tone near `f` in the modulation `m`. Beacons may be 2.5 % off their tones, many times the width of a
/// spectrum's bin over 20 s.
fn depth_near(m: &[f32], rate: f64, f: f64) -> f32 {
    let w = -std::f64::consts::TAU * f / rate;
    let mixed: Vec<Complex32> = m.iter().enumerate().map(|(k, &v)| Complex32::from_polar(v, (w * k as f64) as f32)).collect();
    let room = 0.025 * f;
    // the other tones stay outside: 90 and 150 Hz are the closest
    let d = ((rate / (4.0 * room).max(100.0)) as usize).max(1);
    let mut z: Vec<Complex32> = convolve_same(&mixed, &lowpass(((rate / 12.0) as usize) | 1, room.max(10.0) + 15.0, rate)).into_iter().step_by(d).collect();
    let n = z.len();
    z.resize((4 * n).next_power_of_two(), Complex32::default());
    let size = z.len();
    FftPlanner::new().plan_fft_forward(size).process(&mut z);
    let reach = (room * size as f64 * d as f64 / rate).ceil() as usize;
    let top = (0..=reach).flat_map(|k| [z[k], z[(size - k) % size]]).map(|v| v.norm()).fold(0f32, f32::max);
    2.0 * top / n as f32
}

/// Looks for a VOR or a localizer in `iq` (at `fs`, a few seconds or more): the likeliest carriers in turn, the
/// first that turns out to be one; else what the likeliest one is.
pub fn report(iq: &[Complex32], fs: f64) -> Option<Report> {
    let mut first = None;
    for (off, cnr_db) in carriers(iq, fs).into_iter().take(3) {
        let Some(r) = report_at(iq, fs, off, cnr_db) else { continue };
        if r.kind.is_some() {
            return Some(r);
        }
        first.get_or_insert(r);
    }
    first
}

/// The modulation of the carrier at `off`, its rate and the time of its first sample in the capture.
fn demodulated(iq: &[Complex32], fs: f64, off: f64) -> Option<(Vec<f32>, f64, f64)> {
    // the carrier to zero, then down to ~32 kS/s: room for the subcarrier and its ±480 Hz swing
    let mut x = iq.to_vec();
    Mixer::new(off, fs).process(&mut x);
    let d = ((fs / 32_000.0).floor() as usize).max(1);
    let rate = fs / d as f64;
    let h = lowpass(((fs / 1200.0) as usize) | 1, 12_000.0, fs);
    let x: Vec<Complex32> = if d > 1 { convolve_same(&x, &h).into_iter().step_by(d).collect() } else { x };
    // coherent AM: the carrier itself (everything within 8 Hz of zero) as the phase reference, so noise adds
    // linearly instead of biasing an envelope
    let c = convolve_same(&x, &lowpass(((rate / 2.0) as usize) | 1, 8.0, rate));
    let m: Vec<f32> = x
        .iter()
        .zip(&c)
        .map(|(v, c)| {
            let p = c.norm_sqr();
            if p > 0.0 { (v * c.conj()).re / p - 1.0 } else { 0.0 }
        })
        .collect();
    // the carrier filter is half a second long: its ends, against the zeros beyond the capture, are not to be
    // trusted; times below count from the capture's start
    let edge = (0.5 * rate) as usize;
    if m.len() < 4 * edge {
        return None;
    }
    Some((m[edge..m.len() - edge].to_vec(), rate, edge as f64 / rate))
}

fn report_at(iq: &[Complex32], fs: f64, off: f64, cnr_db: f32) -> Option<Report> {
    if cnr_db < 12.0 {
        return None;
    }
    let (m, rate, t_m) = demodulated(iq, fs, off)?;
    let n = m.len();
    let seconds = n as f64 / rate;
    let depth = |f: f64| 2.0 * tone(&m, rate, f, t_m).norm() / n as f32;
    let mut r = Report { carrier_offset_hz: off, cnr_db, seconds, ..Default::default() };
    r.var_depth = depth(30.0);
    (r.loc90, r.loc150) = (depth_near(&m, rate, 90.0), depth_near(&m, rate, 150.0));

    // the subcarrier: down to zero, ±1 kHz, ~4 kS/s, then its instantaneous frequency
    let sub: Vec<Complex32> = {
        let w = -2.0 * std::f64::consts::PI * SUBCARRIER_HZ / rate;
        let mixed: Vec<Complex32> = m.iter().enumerate().map(|(k, &v)| Complex32::from_polar(v, (w * k as f64) as f32)).collect();
        let d3 = ((rate / 4000.0).round() as usize).max(1);
        let h = lowpass(((rate / 250.0) as usize) | 1, 1000.0, rate);
        convolve_same(&mixed, &h).into_iter().step_by(d3).collect()
    };
    let rate3 = rate / ((rate / 4000.0).round().max(1.0));
    r.sub_depth = 2.0 * (sub.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / sub.len() as f64).sqrt() as f32;
    // frequency between samples k-1 and k belongs half a sample back
    let inst: Vec<f32> = sub.windows(2).map(|w| ((w[1] * w[0].conj()).arg() as f64 * rate3 / (2.0 * std::f64::consts::PI)) as f32).collect();
    let t_inst = t_m + 0.5 / rate3;
    r.ref_deviation_hz = 2.0 * tone(&inst, rate3, 30.0, t_inst).norm() / inst.len() as f32;
    // the reference's phase by matching the known FM (±480 Hz at 30 Hz: index 16) at every phase: works well
    // below the point where a discriminator turns to clicks
    let (ref_phase, lock) = reference_phase_at(&sub, rate3, t_m);

    let is_vor = lock > 3.0 && r.sub_depth > 0.05 && r.var_depth > 0.05;
    let is_ils = !is_vor && r.sub_depth < 0.08 && r.loc90 > 0.06 && r.loc150 > 0.06 && r.loc90 < 0.5 && r.loc150 < 0.5;
    if is_vor {
        r.kind = Some("vor");
        let var = tone(&m, rate, 30.0, t_m);
        let radial = (ref_phase - (var.arg() as f64).to_degrees()).rem_euclid(360.0);
        r.radial_deg = Some(radial);
        // in 3-second pieces: how steady the answer is (multipath and noise make it wander)
        let (per, per3) = ((3.0 * rate) as usize, (3.0 * rate3) as usize);
        let mut diffs = Vec::new();
        for s in 0..(n / per).min(sub.len() / per3) {
            // each piece's time from its own first sample (the rates are not whole numbers)
            let v = tone(&m[s * per..(s + 1) * per], rate, 30.0, t_m + (s * per) as f64 / rate);
            let (q, _) = reference_phase_at(&sub[s * per3..(s + 1) * per3], rate3, t_m + (s * per3) as f64 / rate3);
            let a = q - (v.arg() as f64).to_degrees() - radial;
            diffs.push((a + 180.0).rem_euclid(360.0) - 180.0);
        }
        if diffs.len() >= 3 {
            r.radial_spread_deg = Some((diffs.iter().map(|d| d * d).sum::<f64>() / diffs.len() as f64).sqrt());
        }
    } else if is_ils {
        r.kind = Some("ils");
        r.ddm = Some(r.loc90 - r.loc150);
    }

    let (idents, ident_depth) = morse_ident(&m, rate, IDENT_HZ);
    r.ident_depth = ident_depth;
    r.ident = most_common(&idents);
    r.idents = idents;
    Some(r)
}

/// The 30 Hz reference phase of the subcarrier `z` (around zero, at `rate`, sample 0 at `t0` s), degrees, and how
/// far the best match stands above the average one.
fn reference_phase_at(z: &[Complex32], rate: f64, t0: f64) -> (f64, f32) {
    const BETA: f64 = 480.0 / 30.0;
    let w = 2.0 * std::f64::consts::PI * 30.0;
    // one-second pieces added without phase: the subcarrier's own phase may wander slowly
    let per = (rate as usize).max(1);
    let score = |phi: f64| -> f64 {
        z.chunks(per)
            .enumerate()
            .map(|(s, ch)| {
                let mut acc = Complex32::new(0.0, 0.0);
                for (k, v) in ch.iter().enumerate() {
                    let t = t0 + (s * per + k) as f64 / rate;
                    acc += v * Complex32::from_polar(1.0, (-BETA * (w * t + phi).sin()) as f32);
                }
                acc.norm_sqr() as f64
            })
            .sum()
    };
    let grid: Vec<f64> = (0..180).map(|i| score((2 * i) as f64 * std::f64::consts::PI / 180.0)).collect();
    let k = (0..grid.len()).max_by(|&a, &b| grid[a].total_cmp(&grid[b])).unwrap();
    let (l, c, r) = (grid[(k + 179) % 180], grid[k], grid[(k + 1) % 180]);
    let frac = 0.5 * (l - r) / (l - 2.0 * c + r);
    let deg = 2.0 * (k as f64 + if frac.is_finite() { frac.clamp(-0.5, 0.5) } else { 0.0 });
    let mean = grid.iter().sum::<f64>() / grid.len() as f64;
    (deg.rem_euclid(360.0), (c / mean.max(1e-30)) as f32)
}

/// The name read most often (2–4 characters, as navaids have), if it came at least twice or was the only one.
fn most_common(v: &[String]) -> Option<String> {
    let names: Vec<&String> = v.iter().filter(|s| (2..=4).contains(&s.len())).collect();
    let mut best: Option<(&String, usize)> = None;
    for s in &names {
        let c = names.iter().filter(|t| *t == s).count();
        if best.is_none_or(|(_, b)| c > b) {
            best = Some((s, c));
        }
    }
    best.filter(|&(_, c)| c >= 2 || v.len() == 1).map(|(s, _)| s.clone())
}

const MORSE: [(&str, char); 36] = [
    (".-", 'A'), ("-...", 'B'), ("-.-.", 'C'), ("-..", 'D'), (".", 'E'), ("..-.", 'F'), ("--.", 'G'), ("....", 'H'),
    ("..", 'I'), (".---", 'J'), ("-.-", 'K'), (".-..", 'L'), ("--", 'M'), ("-.", 'N'), ("---", 'O'), (".--.", 'P'),
    ("--.-", 'Q'), (".-.", 'R'), ("...", 'S'), ("-", 'T'), ("..-", 'U'), ("...-", 'V'), (".--", 'W'), ("-..-", 'X'),
    ("-.--", 'Y'), ("--..", 'Z'), ("-----", '0'), (".----", '1'), ("..---", '2'), ("...--", '3'), ("....-", '4'),
    (".....", '5'), ("-....", '6'), ("--...", '7'), ("---..", '8'), ("----.", '9'),
];

/// The Morse name at `tone_hz`: the tone's envelope at 100 Hz, keyed by a threshold halfway between silence and
/// tone, dots and dashes by length, letters and repeats by the gaps. Returns every complete reading and the
/// tone's depth of modulation.
fn morse_ident(m: &[f32], rate: f64, tone_hz: f64) -> (Vec<String>, f32) {
    // to ~1 kHz around the tone, then its envelope smoothed to 100 Hz
    let w = -2.0 * std::f64::consts::PI * tone_hz / rate;
    let mixed: Vec<Complex32> = m.iter().enumerate().map(|(k, &v)| Complex32::from_polar(v, (w * k as f64) as f32)).collect();
    let d1 = ((rate / 1000.0).round() as usize).max(1);
    let r1 = rate / d1 as f64;
    let a: Vec<Complex32> = convolve_same(&mixed, &lowpass(((rate / 100.0) as usize) | 1, 150.0, rate)).into_iter().step_by(d1).collect();
    let d2 = ((r1 / 100.0).round() as usize).max(1);
    let env: Vec<f32> = convolve_same(&a, &lowpass(((r1 / 8.0) as usize) | 1, 30.0, r1)).into_iter().step_by(d2).map(|v| v.norm()).collect();
    let rate2 = r1 / d2 as f64;
    if env.len() < 100 {
        return (Vec::new(), 0.0);
    }
    let mut sorted = env.clone();
    sorted.sort_by(f32::total_cmp);
    let (lo, hi) = (sorted[env.len() / 5], sorted[env.len() * 97 / 100]);
    let depth = 2.0 * hi;
    if hi < 3.0 * lo.max(1e-6) || hi < 0.01 {
        return (Vec::new(), depth);
    }
    let thr = (lo + hi) / 2.0;
    // runs of key-down and key-up, with blips under 30 ms smoothed away
    let mut runs: Vec<(bool, usize)> = Vec::new();
    for &v in &env {
        let on = v > thr;
        match runs.last_mut() {
            Some((s, n)) if *s == on => *n += 1,
            _ => runs.push((on, 1)),
        }
    }
    let min = (0.03 * rate2).ceil() as usize;
    let mut clean: Vec<(bool, usize)> = Vec::new();
    for (on, n) in runs {
        if n < min && !clean.is_empty() {
            clean.last_mut().unwrap().1 += n;
            continue;
        }
        match clean.last_mut() {
            Some((s, k)) if *s == on => *k += n,
            _ => clean.push((on, n)),
        }
    }
    let marks: Vec<usize> = clean.iter().filter(|(on, _)| *on).map(|&(_, n)| n).collect();
    if marks.len() < 2 {
        return (Vec::new(), depth);
    }
    // a dot is the unit: the shorter of the two lengths (dashes are three units)
    let shortest = *marks.iter().min().unwrap() as f64;
    let dots: Vec<f64> = marks.iter().map(|&n| n as f64).filter(|&n| n < 2.0 * shortest).collect();
    let unit = dots.iter().sum::<f64>() / dots.len() as f64;
    let mut idents = Vec::new();
    let mut word = String::new();
    let mut letter = String::new();
    let mut started = false;
    let flush_letter = |letter: &mut String, word: &mut String| {
        if !letter.is_empty() {
            word.push(MORSE.iter().find(|(c, _)| c == letter).map_or('?', |&(_, ch)| ch));
            letter.clear();
        }
    };
    for &(on, n) in &clean {
        let u = n as f64 / unit;
        if on {
            letter.push(if u > 2.0 { '-' } else { '.' });
            started = true;
        } else if started && u > 2.0 {
            flush_letter(&mut letter, &mut word);
            if u > 5.0 {
                // a long silence: the name is complete (repeats come several seconds apart)
                if !word.is_empty() && !word.contains('?') {
                    idents.push(word.clone());
                }
                word.clear();
            }
        }
    }
    // the last reading counts only if the capture went on long enough after it to be sure it was complete
    if clean.last().is_some_and(|&(on, n)| !on && n as f64 / unit > 5.0) {
        flush_letter(&mut letter, &mut word);
        if !word.is_empty() && !word.contains('?') {
            idents.push(word);
        }
    }
    // the first reading may have started before the capture did
    if idents.len() > 1 && clean.first().is_some_and(|&(on, _)| on) {
        idents.remove(0);
    }
    (idents, depth)
}

// ---------- synthesis (tests and the demo) ----------

/// Key-down times of `ident` in Morse at 7 words a minute, repeated every `every` s, starting at `start`.
fn keyed(ident: &str, t: f64, start: f64, every: f64) -> bool {
    let unit = 1.2 / 7.0;
    let mut pattern: Vec<(bool, usize)> = Vec::new();
    for (i, ch) in ident.chars().enumerate() {
        if i > 0 {
            pattern.push((false, 3));
        }
        let code = MORSE.iter().find(|(_, c)| *c == ch).map_or("", |(m, _)| m);
        for (j, s) in code.chars().enumerate() {
            if j > 0 {
                pattern.push((false, 1));
            }
            pattern.push((true, if s == '-' { 3 } else { 1 }));
        }
    }
    if t < start {
        return false;
    }
    let mut u = ((t - start) % every) / unit;
    for (on, n) in pattern {
        if u < n as f64 {
            return on;
        }
        u -= n as f64;
    }
    false
}

/// The modulation (1 + m) of a VOR on `radial_deg`, or a localizer with `ddm`, at time t.
pub fn modulation(t: f64, vor: Option<f64>, ddm: f32, ident: &str) -> f32 {
    let tau = 2.0 * std::f64::consts::PI;
    let mut m = 0.0;
    if let Some(radial) = vor {
        m += 0.3 * (tau * 30.0 * t - radial.to_radians()).cos();
        m += 0.3 * (tau * SUBCARRIER_HZ * t + 16.0 * (tau * 30.0 * t).sin()).cos();
    } else {
        m += (0.2 + ddm as f64 / 2.0) * (tau * 90.0 * t).cos();
        m += (0.2 - ddm as f64 / 2.0) * (tau * 150.0 * t).cos();
    }
    if keyed(ident, t, 1.0, 8.0) {
        m += 0.1 * (tau * IDENT_HZ * t).cos();
    }
    (1.0 + m) as f32
}

/// The modulation of the other beacons at time t: a glide path with `ddm`, a marker, or an NDB called `ident` that keys
/// `tone_hz`. `off`: how far its tones are from what they should be, as a share.
pub fn beacon_modulation(t: f64, kind: &str, ddm: f64, ident: &str, tone_hz: f64, off: f64) -> f32 {
    let tau = std::f64::consts::TAU * (1.0 + off);
    let m = match kind {
        "gs" => (0.4 + ddm / 2.0) * (tau * 90.0 * t).cos() + (0.4 - ddm / 2.0) * (tau * 150.0 * t).cos(),
        // two dashes a second; a dot and a dash in turns; six dots a second
        "outer" | "middle" | "inner" => {
            let (hz, on) = match kind {
                "outer" => (400.0, (2.0 * t).fract() < 0.75),
                "middle" => (1300.0, [(0.0, 0.17), (0.25, 0.5)].iter().any(|(a, len)| (0.0..*len).contains(&(t * 4.0 / 3.0 - a).fract()) && (t * 4.0 / 3.0).fract() >= *a)),
                _ => (3000.0, (6.0 * t).fract() < 0.5),
            };
            if on { 0.95 * (tau * hz * t).cos() } else { 0.0 }
        }
        _ if keyed(ident, t, 1.0, 9.0) => 0.95 * (tau * tone_hz * t).cos(),
        _ => 0.0,
    };
    (1.0 + m) as f32
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }
}

/// `seconds` of a VOR (`vor` = Some(radial)) or a localizer at `offset_hz` in complex baseband at `fs`.
pub fn synth(fs: f64, offset_hz: f64, seconds: f64, vor: Option<f64>, ddm: f32, ident: &str, amplitude: f32, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut g = Lcg(seed);
    (0..(fs * seconds) as usize)
        .map(|i| {
            let t = i as f64 / fs;
            let a = amplitude * modulation(t, vor, ddm, ident);
            Complex32::from_polar(a, (2.0 * std::f64::consts::PI * offset_hz * t) as f32) + Complex32::new(noise * g.next(), noise * g.next())
        })
        .collect()
}

/// `seconds` of another beacon (`beacon_modulation`, its tones where they should be) at `offset_hz`.
pub fn synth_beacon(fs: f64, offset_hz: f64, seconds: f64, kind: &str, ddm: f64, ident: &str, amplitude: f32, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut g = Lcg(seed);
    (0..(fs * seconds) as usize)
        .map(|i| {
            let t = i as f64 / fs;
            let a = amplitude * beacon_modulation(t, kind, ddm, ident, IDENT_HZ, 0.0);
            Complex32::from_polar(a, (2.0 * std::f64::consts::PI * offset_hz * t) as f32) + Complex32::new(noise * g.next(), noise * g.next())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 125_000.0;

    #[test]
    fn radial_and_ident_of_a_vor() {
        for (radial, off) in [(0.0, 3_000.0), (47.0, -21_500.0), (137.5, 40_000.0), (270.0, 0.0), (359.0, -45_000.0)] {
            let x = synth(FS, off, 20.0, Some(radial), 0.0, "TST", 0.3, 0.2, radial as u64 + 1);
            let r = report(&x, FS).expect("a carrier");
            assert_eq!(r.kind, Some("vor"), "{r:?}");
            assert!((r.carrier_offset_hz - off).abs() < 5.0, "{}", r.carrier_offset_hz);
            let err = (r.radial_deg.unwrap() - radial + 180.0).rem_euclid(360.0) - 180.0;
            assert!(err.abs() < 1.5, "radial {radial}: got {:?}", r.radial_deg);
            assert!(r.radial_spread_deg.unwrap() < 1.0, "{r:?}");
            assert!((r.ref_deviation_hz - 480.0).abs() < 30.0, "{}", r.ref_deviation_hz);
            assert!((r.var_depth - 0.3).abs() < 0.03 && (r.sub_depth - 0.3).abs() < 0.05, "{r:?}");
            assert_eq!(r.ident.as_deref(), Some("TST"), "{r:?}");
        }
    }

    #[test]
    fn a_localizer_and_its_side() {
        let x = synth(FS, 12_000.0, 20.0, None, 0.06, "ITST", 0.3, 0.2, 9);
        let r = report(&x, FS).unwrap();
        assert_eq!(r.kind, Some("ils"), "{r:?}");
        assert!((r.ddm.unwrap() - 0.06).abs() < 0.01, "{r:?}");
        assert_eq!(r.ident.as_deref(), Some("ITST"));
    }

    /// One of the other beacons at `off` Hz, its tones `wrong` from what they should be.
    fn beacon(kind: &str, ddm: f64, ident: &str, tone_hz: f64, wrong: f64, off: f64, noise: f32) -> Vec<Complex32> {
        let mut g = Lcg(ident.len() as u64 * 31 + off as u64);
        (0..(FS * 20.0) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                let a = 0.3 * beacon_modulation(t, kind, ddm, ident, tone_hz, wrong);
                // a crystal that warms up
                let turn = std::f64::consts::TAU * (off * t + 0.05 * t * t);
                Complex32::from_polar(a, (turn % std::f64::consts::TAU) as f32) + Complex32::new(noise * g.next(), noise * g.next())
            })
            .collect()
    }

    #[test]
    fn a_glide_path_above_and_below() {
        for (ddm, wrong) in [(0.0, 0.0), (0.175, 0.01), (-0.6, -0.02)] {
            let r = report_of(Service::GlidePath, &beacon("gs", ddm, "", 0.0, wrong, 7_000.0, 0.3), FS, 5_000.0, 50e3).expect("a glide path");
            assert_eq!(r.kind, Some("gs"));
            assert!((r.ddm.unwrap() as f64 - ddm).abs() < 0.03, "{ddm}: {r:?}");
        }
        // a localizer's tones with an error that a crystal may have
        let tones = |t: f64| 1.0 + 0.2 * (565.2 * t).cos() as f32 + 0.2 * (942.0 * t).cos() as f32;
        let x: Vec<Complex32> = (0..(FS * 20.0) as usize).map(|i| Complex32::new(0.3 * tones(i as f64 / FS), 0.0)).collect();
        let r = report(&x, FS).unwrap();
        assert!(r.kind == Some("ils") && r.ddm.unwrap().abs() < 0.01, "{r:?}");
    }

    #[test]
    fn markers_by_their_tone() {
        for kind in ["outer", "middle", "inner"] {
            let r = report_of(Service::Marker, &beacon(kind, 0.0, "", 0.0, 0.015, -3_000.0, 0.3), FS, 0.0, 50e3).unwrap_or_else(|| panic!("{kind}"));
            assert_eq!(r.kind, Some(kind), "{r:?}");
        }
    }

    #[test]
    fn a_non_directional_beacon_says_its_name() {
        for (ident, tone, wrong) in [("KRW", 1020.0, 0.0), ("LO", 400.0, 0.02), ("TST", 1020.0, -0.02)] {
            let x = beacon("ndb", 0.0, ident, tone, wrong, 11_000.0, 0.6);
            let r = report_of(Service::Ndb, &x, FS, 10_000.0, 15e3).unwrap_or_else(|| panic!("{ident}"));
            assert_eq!((r.kind, r.ident.as_deref()), (Some("ndb"), Some(ident)), "{r:?}");
            // another target's
            assert!(report_of(Service::Ndb, &x, FS, -30_000.0, 15e3).is_none());
        }
    }

    #[test]
    fn a_broadcaster_is_none_of_them() {
        let mut g = Lcg(8);
        // words of noise and tones that come and go, as speech and music do
        let mut tones = [0f32; 5];
        let x: Vec<Complex32> = (0..(FS * 20.0) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                if i % 20_000 == 0 {
                    tones = std::array::from_fn(|_| (g.next() + 0.5) * 0.3);
                }
                let a = 1.0 + tones.iter().zip([330.0, 405.0, 1010.0, 1310.0, 2950.0]).map(|(a, f)| a * (std::f64::consts::TAU * f * t).cos() as f32).sum::<f32>() + 0.4 * g.next();
                Complex32::new(0.2 * a, 0.0) + Complex32::new(0.1 * g.next(), 0.1 * g.next())
            })
            .collect();
        for service in [Service::GlidePath, Service::Marker, Service::Ndb] {
            assert!(report_of(service, &x, FS, 0.0, 50e3).is_none(), "{service:?}");
        }
    }

    #[test]
    fn plain_carriers_are_neither() {
        // a carrier with speech-like AM and no navigation tones
        let mut g = Lcg(3);
        let x: Vec<Complex32> = (0..(FS * 10.0) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                let a = 0.3 * (1.0 + 0.4 * ((2.0 * std::f64::consts::PI * 400.0 * t).sin() * (2.0 * std::f64::consts::PI * 3.0 * t).sin()) as f32);
                Complex32::from_polar(a, (2.0 * std::f64::consts::PI * 5000.0 * t) as f32) + Complex32::new(0.2 * g.next(), 0.2 * g.next())
            })
            .collect();
        let r = report(&x, FS).unwrap();
        assert_eq!(r.kind, None, "{r:?}");
        // noise alone has no carrier worth a look
        let n: Vec<Complex32> = (0..(FS * 5.0) as usize).map(|_| Complex32::new(0.2 * g.next(), 0.2 * g.next())).collect();
        assert!(report(&n, FS).is_none());
    }

    #[test]
    fn a_vor_beside_a_stronger_comb() {
        // what a live capture held: a comb of bare lines 8 kHz apart, each stronger than the
        // VOR's carrier 19 kHz below the centre
        let mut x = synth(FS, -19_000.0, 20.0, Some(100.0), 0.0, "TST", 0.08, 0.2, 21);
        for (i, v) in x.iter_mut().enumerate() {
            let t = i as f64 / FS;
            for k in -5..=5 {
                *v += Complex32::from_polar(0.15, (2.0 * std::f64::consts::PI * (2_690.0 + 8_000.0 * k as f64) * t) as f32);
            }
        }
        let r = report(&x, FS).unwrap();
        assert_eq!(r.kind, Some("vor"), "{r:?}");
        assert!((r.carrier_offset_hz + 19_000.0).abs() < 5.0);
        let err = (r.radial_deg.unwrap() - 100.0 + 180.0).rem_euclid(360.0) - 180.0;
        assert!(err.abs() < 2.0, "{r:?}");
    }

    #[test]
    fn weak_vor_still_gives_its_radial() {
        // carrier ~25 dB over the noise in 125 kHz: about 13 dB in the 8 kHz around it
        let x = synth(FS, -8_000.0, 15.0, Some(210.0), 0.0, "WAR", 0.05, 0.25, 77);
        let r = report(&x, FS).unwrap();
        assert_eq!(r.kind, Some("vor"), "{r:?}");
        let err = (r.radial_deg.unwrap() - 210.0 + 180.0).rem_euclid(360.0) - 180.0;
        assert!(err.abs() < 4.0, "{r:?}");
    }
}

#[cfg(test)]
mod probe {
    use super::*;

    #[test]
    #[ignore]
    fn spread_on_a_clean_signal() {
        for (amp, noise) in [(0.4, 0.0), (0.4, 0.15), (0.3, 0.2)] {
            let x = synth(125_000.0, -44_000.0, 20.0, Some(245.0), 0.0, "DMO", amp, noise, 5);
            let r = report(&x, 125_000.0).unwrap();
            println!("amp {amp} noise {noise}: radial {:?} spread {:?}", r.radial_deg, r.radial_spread_deg);
        }
    }
}
