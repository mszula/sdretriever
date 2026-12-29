//! Analogue video: broadcast TV that is still analogue (a vision carrier in AM with a vestigial sideband, colour in PAL,
//! SECAM or NTSC) and video sent in FM (drones' FPV cameras, wireless cameras, amateur TV). Told by its lines: the
//! video, the envelope of an AM signal or what an FM discriminator gives, repeats every 64 µs (625 lines, 50 fields)
//! or 63.56 µs (525 lines, 59.94 fields), and the sync pulse that starts every line puts a long comb of harmonics on
//! that rate. The rate is measured from the comb to a fraction of a hertz, and the lines folded onto one another must
//! show the sync pulse itself, 4.7 µs wide by every standard. Colour (PAL or NTSC, not SECAM) and sound come from their
//! subcarriers.
//!
//! This only tells what the signal is. The picture and the sound are in `picture.rs`, which begins with this report.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{convolve_same, lowpass};

const LINE_625: f64 = 15_625.0;
/// NTSC's line rate (4.5 MHz / 286); monochrome 525-line video used 15 750 Hz.
const LINE_525: f64 = 15_734.264;
const LINE_525_MONO: f64 = 15_750.0;
/// How far a measured line rate may be from a standard's: cameras' crystals and the radio's clock are a few tens of
/// ppm off. GSM's TDMA puts a line at 15 600 Hz, 0.16% from 15 625.
const LINE_TOLERANCE: f64 = 0.001;
/// What game consoles and home computers send through their own modulators, as (line rate, 625 or 525 lines' kind).
/// Their picture chips count whole pixels, so a line of theirs is not quite broadcast TV's, and they draw every field on
/// the same lines, without interlace. The NES for PAL and its clones: 5.3203 MHz over 341 dots; the Mega Drive for PAL,
/// the Atari 2600 for PAL and the ZX Spectrum 128: a 228th of 3.5469 MHz; the Mega Drive for NTSC: 53.693 MHz over 3420.
/// The others' (the ZX Spectrum's 15 625, the C64's 15 639, the NES's 15 746 for NTSC) pass for broadcast TV's.
const CONSOLES: [(f64, u16); 3] = [(15_602.2, 625), (15_556.6, 625), (15_699.8, 525)];
/// Narrower than for a camera: GSM's 15 600 Hz is 0.014% from the NES's line.
const CONSOLE_TOLERANCE: f64 = 0.0001;
/// Broadcast TV's vision carrier holds most of the power within 1 MHz of it (0.63 to 0.8 in a real recording); the
/// strongest line of video in FM a thirtieth.
const CARRIER_SHARE: f64 = 0.2;
/// The video is looked at this fast or a little faster: an eighth of the sync pulse a sample.
const VIDEO_RATE: f64 = 4e6;
/// How much of the capture is looked at: 7 fields at 50 Hz.
const LOOK_S: f64 = 0.14;
/// Harmonics of the line rate counted, and how many of them must stand out of the noise.
const HARMONICS: usize = 20;
const HARMONICS_NEEDED: usize = 12;

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// "am" (a vision carrier with a vestigial sideband, as broadcast TV) or "fm" (FPV and wireless cameras).
    pub modulation: &'static str,
    /// 625 (50 fields a second) or 525 (59.94); a console's or a home computer's own count, 312 or 262 or so.
    pub lines: u16,
    pub field_hz: f32,
    /// The line rate as measured, Hz.
    pub line_hz: f32,
    /// The line sync's width, µs.
    pub sync_us: f32,
    /// Harmonics of the line rate, of the first 20, that stand 10 dB out of the noise between them.
    pub harmonics: u8,
    /// "PAL", "NTSC", "PAL-M" or "PAL-N", when a colour subcarrier shows. SECAM is never named: its subcarriers rest
    /// on harmonics of the line rate, where the picture itself puts lines.
    pub colour: Option<&'static str>,
    /// The sound carrier's distance above the vision carrier (AM), or the sound subcarrier (FM), MHz.
    pub sound_mhz: Option<f32>,
    /// The broadcast system the lines and the sound's distance make: "B/G", "D/K", "I", "L", "M" or "N".
    pub system: Option<&'static str>,
    /// A game console or a home computer, told by a line rate that no broadcaster uses.
    pub console: bool,
    /// Sync at the carrier's peak (AM's usual negative modulation, or FM with sync at the low frequency).
    pub negative: bool,
    /// The vision carrier (AM), or the middle of the FM signal, from the capture's centre, Hz.
    pub carrier_offset_hz: f64,
}

/// What the lines of one demodulated video say.
struct Lines {
    line_hz: f64,
    harmonics: usize,
    sync_us: f64,
    negative: bool,
}

/// Analogue video in a signal `offset_hz` from the centre of `iq` and about `width_hz` wide.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64, width_hz: f64) -> Option<Report> {
    let n = iq.len().min((LOOK_S * fs) as usize);
    if (n as f64) < 0.06 * fs || fs < 2e6 {
        return None;
    }
    let x = &iq[..n];
    let psd = Psd::of(x, fs);
    let d = ((fs / VIDEO_RATE).floor() as usize).max(1);
    let rate = fs / d as f64;
    let lo = (offset_hz - width_hz / 2.0 - 0.5e6).max(-fs * 0.48);
    let hi = (offset_hz + width_hz / 2.0 + 0.5e6).min(fs * 0.48);
    let low = lowpass(crate::filter::taps_for(65, 4e6, fs), (0.45 * rate).min(1.0e6), fs);
    // AM: the strongest line in the signal, if it stands well out of what is around it, is a vision carrier
    let stands = |f: f64, p: f64| p > 10.0 * psd.median(f - 1e6, f + 1e6) && psd.share(f, 1e6) > CARRIER_SHARE;
    let am = psd.peak(lo, hi).filter(|&(f, p)| stands(f, p)).and_then(|(vision, _)| {
        let y = convolve_same(&shift(x, fs, -vision), &low);
        let env: Vec<f32> = y.iter().step_by(d).map(|v| v.norm()).collect();
        lines(&env, rate).map(|l| (vision, l, env))
    });
    // FM: about the signal's middle, the discriminator
    let centre = psd.centroid(lo, hi).unwrap_or(offset_hz);
    let fm = (width_hz > 1.5e6).then(|| {
        let y = shift(x, fs, -centre);
        let cut = width_hz / 2.0 + 0.5e6;
        let y = if cut < 0.45 * fs { convolve_same(&y, &lowpass(crate::filter::taps_for(33, 4e6, fs), cut, fs)) } else { y };
        let disc: Vec<f32> = y.windows(2).map(|w| (w[1] * w[0].conj()).arg()).collect();
        let video: Vec<f32> = if d > 1 {
            let c: Vec<Complex32> = disc.iter().map(|&v| Complex32::new(v, 0.0)).collect();
            convolve_same(&c, &low).iter().step_by(d).map(|v| v.re).collect()
        } else {
            disc.clone()
        };
        lines(&video, rate).map(|l| {
            let level: Vec<f32> = y.iter().step_by(d).map(|v| v.norm()).collect();
            (disc, l, video, level)
        })
    });
    let fm = fm.flatten();
    // A dark picture in FM stays at one frequency but for the syncs, which makes a strong line too, and the 2 MHz about it
    // have an envelope with the syncs in it. The whole signal's level tells: in FM it is steady, in AM it is the video
    let (am, fm) = match (am, fm) {
        (Some((_, l, env)), Some(f)) if swing(&f.3, rate, l.line_hz) < 0.5 * swing(&env, rate, l.line_hz) => (None, Some(f)),
        (Some(a), _) => (Some(a), None),
        (None, f) => (None, f),
    };
    let (modulation, carrier, l, sub, video) = match (am, fm) {
        (Some((vision, l, env)), _) => ("am", vision, l, Subcarriers::am(&psd, vision), env),
        (None, Some((disc, l, video, _))) => ("fm", centre, l, Subcarriers::fm(&disc, fs), video),
        _ => return None,
    };
    let console = console_lines(l.line_hz);
    let lines_n = console.unwrap_or(if (l.line_hz / LINE_625 - 1.0).abs() < LINE_TOLERANCE { 625 } else { 525 });
    let colour = sub.colour(lines_n);
    let sound_mhz = sub.sound(lines_n, colour);
    let system = if modulation == "am" { system_of(lines_n, sound_mhz, l.negative) } else { None };
    let per_field = console.map(|n| field_lines(&video, rate, l.line_hz, n / 2));
    Some(Report {
        modulation,
        lines: per_field.unwrap_or(lines_n),
        field_hz: (l.line_hz / per_field.map_or(lines_n as f64 / 2.0, |n| n as f64)) as f32,
        line_hz: l.line_hz as f32,
        sync_us: l.sync_us as f32,
        harmonics: l.harmonics as u8,
        colour,
        sound_mhz,
        system,
        console: console.is_some(),
        negative: l.negative,
        carrier_offset_hz: carrier,
    })
}

/// The line rate that a measured one stands for: a standard's, or a console's.
pub(crate) fn nominal_line(line_hz: f64) -> f64 {
    let all = [LINE_625, LINE_525, LINE_525_MONO].into_iter().chain(CONSOLES.iter().map(|&(hz, _)| hz));
    all.min_by(|a, b| (line_hz - a).abs().total_cmp(&(line_hz - b).abs())).unwrap_or(LINE_625)
}

/// The kind of lines (625 or 525) of a console or a home computer that draws `line_hz` lines a second.
fn console_lines(line_hz: f64) -> Option<u16> {
    CONSOLES.iter().find(|&&(hz, _)| (line_hz / hz - 1.0).abs() < CONSOLE_TOLERANCE).map(|&(_, n)| n)
}

/// How many lines a console's field has, `about` or one or two off it: the count at which the next five fields are most
/// like the first, each line taken for its mean. That leaves the field syncs, and little of the picture.
fn field_lines(video: &[f32], rate: f64, line_hz: f64, about: u16) -> u16 {
    let line = rate / line_hz;
    let w = (line.round() as usize).max(1);
    let mean = video.iter().sum::<f32>() as f64 / video.len().max(1) as f64;
    let mut sum = video.iter().take(w).map(|&v| v as f64).sum::<f64>();
    let mut smooth = Vec::with_capacity(video.len());
    for i in 0..video.len().saturating_sub(w) {
        smooth.push(sum / w as f64 - mean);
        sum += (video[i + w] - video[i]) as f64;
    }
    let alike = |n: u16| -> f64 {
        (1..=5)
            .map(|k| ((k * n as usize) as f64 * line).round() as usize)
            .filter(|&lag| lag < smooth.len())
            .map(|lag| smooth.iter().zip(&smooth[lag..]).map(|(a, b)| a * b).sum::<f64>() / (smooth.len() - lag) as f64)
            .sum()
    };
    (about - 1..=about + 2).map(|n| (n, alike(n))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(about, |(n, _)| n)
}

fn system_of(lines: u16, sound_mhz: Option<f32>, negative: bool) -> Option<&'static str> {
    let s = sound_mhz?;
    let near = |mhz: f32| (s - mhz).abs() < 0.05;
    match lines {
        625 if near(5.5) => Some("B/G"),
        625 if near(6.0) => Some("I"),
        625 if near(6.5) => Some(if negative { "D/K" } else { "L" }),
        625 if near(4.5) => Some("N"),
        525 if near(4.5) => Some("M"),
        _ => None,
    }
}

/// `x` moved by `hz`.
fn shift(x: &[Complex32], fs: f64, hz: f64) -> Vec<Complex32> {
    let step = hz / fs;
    x.iter().enumerate().map(|(i, v)| v * Complex32::from_polar(1.0, (std::f64::consts::TAU * (step * i as f64).fract()) as f32)).collect()
}

/// The line rate of `video` (at `rate`), from its comb of harmonics, and the sync pulse in the lines folded on it.
fn lines(video: &[f32], rate: f64) -> Option<Lines> {
    let m = video.len().next_power_of_two();
    let mean = video.iter().sum::<f32>() / video.len() as f32;
    let mut buf: Vec<Complex32> = vec![Complex32::default(); m];
    let w = crate::sweep::hann(video.len());
    for (b, (&v, &w)) in buf.iter_mut().zip(video.iter().zip(&w)) {
        *b = Complex32::new((v - mean) * w, 0.0);
    }
    FftPlanner::new().plan_fft_forward(m).process(&mut buf);
    let p: Vec<f64> = buf[..m / 2].iter().map(|v| v.norm_sqr() as f64).collect();
    let hz_bin = rate / m as f64;
    let at = |hz: f64| -> f64 {
        // the strongest of the three bins about hz: the comb's lines fall between bins
        let k = (hz / hz_bin).round() as usize;
        (k.saturating_sub(1)..=(k + 1).min(p.len() - 1)).map(|i| p[i]).fold(0.0, f64::max)
    };
    let floor = |hz: f64, f: f64| -> f64 {
        let (a, b) = (((hz + 0.25 * f) / hz_bin) as usize, ((hz + 0.45 * f) / hz_bin) as usize);
        let mut v: Vec<f64> = p[a.min(p.len() - 1)..b.min(p.len())].to_vec();
        if v.is_empty() {
            return f64::MAX;
        }
        v.sort_by(f64::total_cmp);
        v[v.len() / 2].max(1e-30)
    };
    let top = HARMONICS.min(((0.4 * rate).min(1.0e6) / LINE_625) as usize);
    // the rate whose harmonics together stand out most, near each standard's
    let score = |f: f64| -> f64 { (1..=top).map(|k| (at(k as f64 * f) / floor(k as f64 * f, f)).min(1e4).log10()).sum() };
    let mut best = (0.0, f64::MIN);
    let broadcast = [LINE_625, LINE_525, LINE_525_MONO].map(|hz| (hz, LINE_TOLERANCE, 120));
    let consoles = CONSOLES.map(|(hz, _)| (hz, CONSOLE_TOLERANCE, 12));
    for (centre, tolerance, steps) in broadcast.into_iter().chain(consoles) {
        let span = centre * tolerance * 1.5;
        for i in 0..=steps {
            let f = centre - span + 2.0 * span * i as f64 / steps as f64;
            let s = score(f);
            if s > best.1 {
                best = (f, s);
            }
        }
    }
    let f0 = best.0;
    let harmonics = (1..=top).filter(|&k| at(k as f64 * f0) > 10.0 * floor(k as f64 * f0, f0)).count();
    if harmonics < HARMONICS_NEEDED.min(top) {
        return None;
    }
    // folded on the rate that makes the sharpest line
    let mut fine = (f0, f64::MIN, Vec::new());
    for i in -20..=20 {
        let f = f0 + i as f64 * 0.05;
        let prof = fold(video, rate, f);
        let v = variance(&prof);
        if v > fine.1 {
            fine = (f, v, prof);
        }
    }
    let (line_hz, _, prof) = fine;
    let standard = [LINE_625, LINE_525, LINE_525_MONO].iter().any(|&s| (line_hz / s - 1.0).abs() < LINE_TOLERANCE);
    if !standard && console_lines(line_hz).is_none() {
        return None;
    }
    let (sync_us, _, negative) = sync(&prof, line_hz)?;
    Some(Lines { line_hz, harmonics, sync_us, negative })
}

const BINS: usize = 256;

/// `video` averaged over its lines, in BINS steps of a line.
fn fold(video: &[f32], rate: f64, line_hz: f64) -> Vec<f64> {
    let (mut sum, mut count) = (vec![0f64; BINS], vec![0u32; BINS]);
    let step = line_hz / rate;
    for (i, &v) in video.iter().enumerate() {
        let b = (((i as f64 * step).fract()) * BINS as f64) as usize % BINS;
        sum[b] += v as f64;
        count[b] += 1;
    }
    sum.iter().zip(&count).map(|(s, &c)| s / c.max(1) as f64).collect()
}

/// How far `level` goes up and down with the lines, of its mean.
fn swing(level: &[f32], rate: f64, line_hz: f64) -> f64 {
    let q = fold(level, rate, line_hz);
    let (lo, hi) = q.iter().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    (hi - lo) / (q.iter().sum::<f64>() / q.len() as f64).max(1e-30)
}

fn variance(x: &[f64]) -> f64 {
    let m = x.iter().sum::<f64>() / x.len() as f64;
    x.iter().map(|v| (v - m).powi(2)).sum::<f64>() / x.len() as f64
}

/// The line sync in a folded line, either way up: its width (µs), its depth over the line's whole span, and whether it
/// lies at the top. The sync is the extreme of the line, with blanking on both sides of it: 1.5 µs of front porch
/// before it and 4.7 µs or more of back porch after it.
fn sync(prof: &[f64], line_hz: f64) -> Option<(f64, f64, bool)> {
    let us = 1e6 / line_hz / BINS as f64; // µs a bin
    let b = |t_us: f64| (t_us / us).round() as isize;
    let get = |q: &[f64], i: isize| q[i.rem_euclid(BINS as isize) as usize];
    let mut found: Option<(f64, f64, bool)> = None;
    for negative in [true, false] {
        // smoothed over three bins, sync up
        let q: Vec<f64> = (0..BINS as isize)
            .map(|i| (get(prof, i - 1) + get(prof, i) + get(prof, i + 1)) / 3.0 * if negative { 1.0 } else { -1.0 })
            .collect();
        let top = (0..BINS).max_by(|&a, &c| q[a].total_cmp(&q[c])).unwrap() as isize;
        let tip = q[top as usize];
        let low = q.iter().cloned().fold(f64::MAX, f64::min);
        // the middle of the pulse's top
        let high = tip - 0.25 * (tip - low);
        let (mut a, mut c) = (top, top);
        while get(&q, a - 1) > high && top - a < BINS as isize / 4 {
            a -= 1;
        }
        while get(&q, c + 1) > high && c - top < BINS as isize / 4 {
            c += 1;
        }
        let i0 = (a + c) / 2;
        // blanking, right after the pulse and just before it
        let mean = |a: isize, c: isize| (a..=c).map(|i| get(&q, i)).sum::<f64>() / (c - a + 1) as f64;
        let after = mean(i0 + b(4.0), i0 + b(6.0));
        let before = mean(i0 - b(3.6), i0 - b(2.9));
        let blank = (after + before) / 2.0;
        let depth = (tip - blank) / (tip - low).max(1e-12);
        if depth < 0.12 || (after - before).abs() > 0.3 * (tip - blank) {
            continue;
        }
        let half = (tip + blank) / 2.0;
        let mut l = i0;
        while get(&q, l - 1) > half && i0 - l < BINS as isize / 4 {
            l -= 1;
        }
        let mut r = i0;
        while get(&q, r + 1) > half && r - i0 < BINS as isize / 4 {
            r += 1;
        }
        let width = (r - l + 1) as f64 * us;
        // nothing else in the line comes near the sync's level
        let elsewhere = (r + b(2.0)..l + BINS as isize - b(2.0)).map(|i| get(&q, i)).fold(f64::MIN, f64::max);
        if !(3.5..=6.5).contains(&width) || elsewhere > half {
            continue;
        }
        if found.is_none_or(|f| depth > f.1) {
            found = Some((width, depth, negative));
        }
    }
    found
}

/// A power spectrum, averaged over the capture.
pub(crate) struct Psd {
    p: Vec<f64>,
    fs: f64,
}

impl Psd {
    const N: usize = 16384;

    pub(crate) fn of(x: &[Complex32], fs: f64) -> Psd {
        let fft = FftPlanner::new().plan_fft_forward(Self::N);
        let w = crate::sweep::hann(Self::N);
        let mut p = vec![0f64; Self::N];
        for c in x.chunks_exact(Self::N) {
            let mut buf: Vec<Complex32> = c.iter().zip(&w).map(|(v, &w)| v * w).collect();
            fft.process(&mut buf);
            for (a, v) in p.iter_mut().zip(&buf) {
                *a += v.norm_sqr() as f64;
            }
        }
        Psd { p, fs }
    }

    fn hz(&self, k: usize) -> f64 {
        let k = if k >= Self::N / 2 { k as f64 - Self::N as f64 } else { k as f64 };
        k * self.fs / Self::N as f64
    }

    /// Bins from `lo` to `hi` Hz, in order of frequency.
    fn range(&self, lo: f64, hi: f64) -> impl Iterator<Item = usize> + '_ {
        let (a, c) = ((lo / self.fs * Self::N as f64).ceil() as isize, (hi / self.fs * Self::N as f64).floor() as isize);
        (a..=c).map(|k| k.rem_euclid(Self::N as isize) as usize)
    }

    pub(crate) fn peak(&self, lo: f64, hi: f64) -> Option<(f64, f64)> {
        self.range(lo, hi).max_by(|&a, &b| self.p[a].total_cmp(&self.p[b])).map(|k| (self.hz(k), self.p[k]))
    }

    /// How much of the power within `span` of `hz` lies in the line at `hz`.
    fn share(&self, hz: f64, span: f64) -> f64 {
        let hold = 3.0 * self.fs / Self::N as f64;
        let sum = |s: f64| self.range(hz - s, hz + s).map(|k| self.p[k]).sum::<f64>();
        sum(hold) / sum(span).max(1e-30)
    }

    fn median(&self, lo: f64, hi: f64) -> f64 {
        let lo = lo.max(-self.fs * 0.48);
        let hi = hi.min(self.fs * 0.48);
        let mut v: Vec<f64> = self.range(lo, hi).map(|k| self.p[k]).collect();
        if v.is_empty() {
            return f64::MAX;
        }
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    }

    /// The middle of the power from `lo` to `hi` over the noise.
    fn centroid(&self, lo: f64, hi: f64) -> Option<f64> {
        let noise = self.median(-self.fs * 0.48, self.fs * 0.48);
        let (mut s, mut w) = (0.0, 0.0);
        for k in self.range(lo, hi) {
            let e = (self.p[k] - noise).max(0.0);
            s += e * self.hz(k);
            w += e;
        }
        (w > 0.0).then(|| s / w)
    }

    /// The strongest bin within `span` of `hz` over the median of the 600 kHz about it (which a falling or rising
    /// noise floor, as FM's, moves together with it), or none outside the capture.
    fn standout(&self, hz: f64, span: f64) -> f64 {
        if hz.abs() > self.fs * 0.47 {
            return 0.0;
        }
        self.peak(hz - span, hz + span).map_or(0.0, |(_, p)| p / self.median(hz - 300e3, hz + 300e3).max(1e-30))
    }
}

/// The colour and sound subcarriers: how far each candidate stands out.
struct Subcarriers {
    /// (system, how far its subcarrier stands out)
    colour: Vec<(&'static str, f64)>,
    /// (MHz, how far the sound there stands out)
    sound: Vec<(f32, f64)>,
}

pub(crate) const PAL_HZ: f64 = 4_433_618.75;
pub(crate) const NTSC_HZ: f64 = 3_579_545.45;
pub(crate) const PAL_M_HZ: f64 = 3_575_611.49;
pub(crate) const PAL_N_HZ: f64 = 3_582_056.25;
const SOUND_MHZ: [f32; 4] = [4.5, 5.5, 6.0, 6.5];

impl Subcarriers {
    /// Above a vision carrier at `vision`, in the capture's own spectrum.
    fn am(psd: &Psd, vision: f64) -> Subcarriers {
        Self::read(|hz, span| psd.standout(vision + hz, span))
    }

    /// In the spectrum of an FM discriminator's output.
    fn fm(disc: &[f32], fs: f64) -> Subcarriers {
        let x: Vec<Complex32> = disc.iter().map(|&v| Complex32::new(v, 0.0)).collect();
        let psd = Psd::of(&x, fs);
        Self::read(|hz, span| psd.standout(hz, span))
    }

    fn read(standout: impl Fn(f64, f64) -> f64) -> Subcarriers {
        // the colour burst's line at the subcarrier, within a couple of kHz; PAL turns its V axis over every line,
        // which puts lines half the line rate either side of it, often stronger than its own
        let pal = [0.0, -LINE_625 / 2.0, LINE_625 / 2.0].iter().map(|d| standout(PAL_HZ + d, 1.5e3)).fold(0.0, f64::max);
        let colour = vec![
            ("PAL", pal),
            ("NTSC", standout(NTSC_HZ, 1.5e3)),
            ("PAL-M", standout(PAL_M_HZ, 1.5e3)),
            ("PAL-N", standout(PAL_N_HZ, 1.5e3)),
        ];
        // the sound: a carrier FM'd some 50 kHz each way, so the strongest bin within 60 kHz
        let sound = SOUND_MHZ.iter().map(|&mhz| (mhz, standout(mhz as f64 * 1e6, 60e3))).collect();
        Subcarriers { colour, sound }
    }

    /// The sound that stands out most among those used with `lines` and `colour`: at 4.5 MHz with 525 lines or PAL-N, since
    /// PAL's own colour subcarrier lies right beside it.
    fn sound(&self, lines: u16, colour: Option<&str>) -> Option<f32> {
        let fits = |mhz: f32| mhz > 5.0 || lines == 525 || colour != Some("PAL");
        self.sound.iter().filter(|&&(mhz, s)| fits(mhz) && s > 30.0).max_by(|a, b| a.1.total_cmp(&b.1)).map(|&(mhz, _)| mhz)
    }

    /// The colour system that stands out most among those used with `lines`.
    fn colour(&self, lines: u16) -> Option<&'static str> {
        let fits = |s: &str| if lines == 625 { matches!(s, "PAL" | "PAL-N") } else { matches!(s, "NTSC" | "PAL-M") };
        // the spectrum is averaged over a hundred pieces or so, so the floor between the lines varies by a tenth
        self.colour.iter().filter(|(s, v)| fits(s) && *v > 3.0).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(s, _)| *s)
    }
}

// ---------------------------------------------------------------- synthesis (tests and the demo)

pub mod synth {
    use super::*;

    /// A composite video signal at time `t`: -0.3 at the sync's tip, 0 at blanking, 0.7 at white. Colour bars over
    /// the top half of each field, a moving gradient under them, a colour burst after every sync when `colour`.
    pub fn composite(t: f64, lines: u16, colour: bool) -> f32 {
        let (fh, back, active, fsc) = if lines == 625 { (LINE_625, 5.7e-6, 52e-6, PAL_HZ) } else { (LINE_525, 4.7e-6, 52.66e-6, NTSC_HZ) };
        let n = lines as i64;
        let halves = t * fh * 2.0;
        let half = (halves.floor() as i64).rem_euclid(2 * n);
        let in_half = halves.fract() / (2.0 * fh);
        // the field syncs: broad pulses over two and a half lines at the start of each field
        if half < 5 || (n..n + 5).contains(&half) {
            return if in_half < 0.5 / fh - 4.7e-6 { -0.3 } else { 0.0 };
        }
        let line = (half / 2) % n;
        let pos = (t * fh).fract() / fh;
        let sync = 4.7e-6;
        if pos < sync {
            return -0.3;
        }
        let phase = std::f64::consts::TAU * fsc * t;
        // PAL turns the V axis over every line
        let v_sign = if lines == 625 && line % 2 == 1 { -1.0 } else { 1.0 };
        if pos < sync + back {
            let burst = (sync + 0.9e-6..sync + 0.9e-6 + 2.25e-6).contains(&pos);
            return if colour && burst { (0.15 * (phase + v_sign * 2.356).sin()) as f32 } else { 0.0 };
        }
        let field_line = line % (n / 2);
        if pos >= sync + back + active || field_line < 22 {
            return 0.0;
        }
        let x = (pos - sync - back) / active;
        if field_line < n / 4 {
            const LUMA: [f64; 8] = [0.7, 0.62, 0.49, 0.43, 0.28, 0.21, 0.08, 0.0];
            const CHROMA: [(f64, f64); 8] = [(0.0, 0.0), (0.31, 3.0), (0.44, 5.0), (0.41, 4.0), (0.41, 0.9), (0.44, 1.9), (0.31, 0.2), (0.0, 0.0)];
            let bar = ((x * 8.0) as usize).min(7);
            let (amp, ph) = CHROMA[bar];
            let c = if colour { amp * (phase + v_sign * ph).sin() } else { 0.0 };
            return (LUMA[bar] + 0.7 * c * 0.5) as f32;
        }
        (0.35 + 0.3 * (std::f64::consts::TAU * (x * 2.0 + t * 0.7)).sin()) as f32
    }

    pub struct Noise(pub u64);
    impl Noise {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        pub fn gauss(&mut self) -> f32 {
            let (u, v) = (self.next().max(1e-12), self.next());
            ((-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()) as f32
        }
    }

    /// Broadcast analogue TV as a radio receives it at `fs`: the vision carrier `vision_hz` from the centre, in AM
    /// with negative modulation and a vestigial lower sideband (0.75 MHz), the FM sound carrier `sound_mhz` above it
    /// 13 dB down, the transmitter's clock `drift` off (the line rate and the colour with it), noise of `sigma`.
    #[allow(clippy::too_many_arguments)]
    pub fn am(fs: f64, vision_hz: f64, seconds: f64, lines: u16, colour: bool, sound_mhz: f64, drift: f64, sigma: f32, seed: u64) -> Vec<Complex32> {
        let n = (fs * seconds) as usize;
        let start = 0.0123;
        let a: Vec<Complex32> = (0..n)
            .map(|i| {
                let t = (start + i as f64 / fs) * (1.0 + drift);
                Complex32::new(1.0 - 0.875 * (composite(t, lines, colour) + 0.3), 0.0)
            })
            .collect();
        // the vestigial sideband: from 0.75 MHz below the vision carrier to 5 MHz above (4.2 in 525 lines), or the
        // capture's edge
        let hi = (if lines == 625 { 5.0e6 } else { 4.2e6f64 }).min(fs * 0.47 - vision_hz);
        let (lo, mid) = (-0.75e6, (hi - 0.75e6) / 2.0);
        let half = (hi - lo) / 2.0;
        let a = shift(&a, fs, -mid);
        let a = convolve_same(&a, &lowpass(crate::filter::taps_for(129, 9.14e6, fs), half, fs));
        let a = shift(&a, fs, mid + vision_hz);
        let mut noise = Noise(seed);
        let sound = vision_hz + sound_mhz * 1e6;
        let mut phase = 0.0f64;
        a.iter()
            .enumerate()
            .map(|(i, v)| {
                let t = i as f64 / fs;
                phase += (sound + 50e3 * (std::f64::consts::TAU * 1e3 * t).sin()) / fs;
                let s = if sound.abs() < fs * 0.48 { Complex32::from_polar(0.22, (std::f64::consts::TAU * phase.fract()) as f32) } else { Complex32::default() };
                (v * 0.5 + s * 0.5 + Complex32::new(sigma * noise.gauss(), sigma * noise.gauss())) * 0.5
            })
            .collect()
    }

    /// A game console on a TV set's aerial socket: `line_hz` lines a second, every field on the same `per_field` ones,
    /// black and white, from a modulator that sends both sidebands whole.
    pub fn console(fs: f64, vision_hz: f64, seconds: f64, line_hz: f64, per_field: u16, sigma: f32, seed: u64) -> Vec<Complex32> {
        let mut noise = Noise(seed);
        (0..(fs * seconds) as usize)
            .map(|i| {
                let t = i as f64 / fs;
                // the first field of a broadcast picture over and over, at the console's own pace
                let v = composite((t * line_hz + 100.0) % per_field as f64 / LINE_625, 625, false);
                let a = 0.4 * (1.0 - 0.875 * (v + 0.3));
                Complex32::from_polar(a, (std::f64::consts::TAU * (vision_hz * t).fract()) as f32)
                    + Complex32::new(sigma * noise.gauss(), sigma * noise.gauss())
            })
            .collect()
    }

    /// Video sent in FM, as an FPV camera's transmitter sends it: `deviation_hz` for the whole span of the video, a
    /// sound subcarrier at `sound_mhz` in it, the middle `centre_hz` from the capture's centre.
    #[allow(clippy::too_many_arguments)]
    pub fn fm(fs: f64, centre_hz: f64, seconds: f64, lines: u16, colour: bool, sound_mhz: f64, deviation_hz: f64, drift: f64, sigma: f32, seed: u64) -> Vec<Complex32> {
        let n = (fs * seconds) as usize;
        let mut noise = Noise(seed);
        let mut phase = 0.0f64;
        let start = 0.0077;
        (0..n)
            .map(|i| {
                let t = (start + i as f64 / fs) * (1.0 + drift);
                let audio = 0.1 * (std::f64::consts::TAU * sound_mhz * 1e6 * t + 3.0 * (std::f64::consts::TAU * 1e3 * t).sin()).cos();
                let v = composite(t, lines, colour) as f64 - 0.2 + audio;
                phase += (centre_hz + deviation_hz * v) / fs;
                phase = phase.fract();
                Complex32::from_polar(0.4, (std::f64::consts::TAU * phase) as f32) + Complex32::new(sigma * noise.gauss(), sigma * noise.gauss())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pal_broadcast_in_a_tv_channel_capture() {
        let fs = 64e6 / 7.0;
        // channel E39's vision carrier, 2.75 MHz below its centre, a little off; the station's clock 40 ppm fast
        let x = synth::am(fs, -2.75e6 + 1.8e3, 0.12, 625, true, 5.5, 40e-6, 0.03, 1);
        let r = report(&x, fs, -0.5e6, 7e6).expect("read");
        assert_eq!((r.modulation, r.lines, r.colour, r.system), ("am", 625, Some("PAL"), Some("B/G")), "{r:?}");
        assert!((r.line_hz as f64 - LINE_625 * (1.0 + 40e-6)).abs() < 0.5, "{r:?}");
        assert!((4.0..5.4).contains(&r.sync_us) && r.negative, "{r:?}");
        assert!((r.carrier_offset_hz - (-2.75e6 + 1.8e3)).abs() < 2e3, "{r:?}");
    }

    #[test]
    fn ntsc_broadcast_in_a_6_mhz_channel() {
        let fs = 48e6 / 7.0;
        let x = synth::am(fs, -1.75e6 - 2.5e3, 0.12, 525, true, 4.5, -25e-6, 0.03, 2);
        let r = report(&x, fs, 0.0, 5.5e6).expect("read");
        assert_eq!((r.modulation, r.lines, r.colour, r.system), ("am", 525, Some("NTSC"), Some("M")), "{r:?}");
        assert!((r.field_hz - 59.94).abs() < 0.01, "{r:?}");
    }

    #[test]
    fn fpv_cameras_in_fm() {
        let fs = 20e6;
        for (lines, colour, seed) in [(625, Some("PAL"), 3), (525, Some("NTSC"), 4)] {
            // some 17 dB over the noise in the signal's width: colour needs more than the lines
            let x = synth::fm(fs, -2.5e6, 0.08, lines, true, 6.5, 3e6, 60e-6, 0.04, seed);
            let r = report(&x, fs, -2.5e6, 14e6).unwrap_or_else(|| panic!("{lines}"));
            assert_eq!((r.modulation, r.lines, r.colour, r.sound_mhz, r.system), ("fm", lines, colour, Some(6.5), None), "{r:?}");
            assert!((4.0..5.4).contains(&r.sync_us), "{r:?}");
        }
        // black and white, and weak: some 5 dB over the noise
        let x = synth::fm(fs, 1e6, 0.08, 625, false, 6.0, 3e6, 0.0, 0.25, 5);
        let r = report(&x, fs, 1e6, 14e6).expect("weak");
        assert_eq!((r.lines, r.colour), (625, None), "{r:?}");
        let x = synth::fm(fs, 1e6, 0.08, 625, false, 6.0, 3e6, 0.0, 0.04, 5);
        assert_eq!(report(&x, fs, 1e6, 14e6).and_then(|r| r.sound_mhz), Some(6.0));
    }

    #[test]
    fn a_strong_line_in_fm_is_no_vision_carrier() {
        // a wireless TV sender with a dark picture: nearly all the time at one frequency, which makes a line far over the
        // rest, and the syncs 1.2 MHz from it, so that what 2 MHz about the line hold has an envelope with the syncs in it
        let fs = 20e6;
        let mut noise = synth::Noise(6);
        let mut phase = 0.0f64;
        let x: Vec<Complex32> = (0..(fs * 0.14) as usize)
            .map(|i| {
                let v = synth::composite(i as f64 / fs, 625, false).min(0.04) as f64;
                phase = (phase + (0.3e6 + 4e6 * v) / fs).fract();
                Complex32::from_polar(0.4, (std::f64::consts::TAU * phase) as f32)
                    + Complex32::new(0.03 * noise.gauss(), 0.03 * noise.gauss())
            })
            .collect();
        let r = report(&x, fs, 0.0, 10e6).expect("video");
        assert_eq!((r.modulation, r.lines), ("fm", 625), "{r:?}");
    }

    #[test]
    fn game_consoles_draw_lines_of_their_own() {
        let fs = 10e6;
        for (hz, per_field, seed) in [(15_602.2, 312, 11), (15_556.6, 313, 12), (15_699.8, 262, 13)] {
            // the console's crystal and the radio's together 60 ppm off
            let x = synth::console(fs, 2.5e6, 0.14, hz * (1.0 + 60e-6), per_field, 0.02, seed);
            let r = report(&x, fs, 0.0, 7.5e6).unwrap_or_else(|| panic!("{hz}"));
            assert_eq!((r.modulation, r.lines, r.console), ("am", per_field, true), "{r:?}");
            assert!((r.field_hz as f64 - hz / per_field as f64).abs() < 0.05, "{r:?}");
        }
        // GSM's frames repeat 15 600 times a second to a part in a million, the NES's lines 15 602
        assert_eq!(console_lines(15_600.0 * (1.0 + 20e-6)), None);
    }

    #[test]
    fn what_is_not_video() {
        let fs = 20e6;
        let mut noise = synth::Noise(9);
        let n = (fs * 0.08) as usize;
        let hiss: Vec<Complex32> = (0..n).map(|_| Complex32::new(0.1 * noise.gauss(), 0.1 * noise.gauss())).collect();
        assert!(report(&hiss, fs, 0.0, 10e6).is_none());
        // a carrier in AM with a 15 625 Hz tone: the rate, but no comb and no sync
        let tone: Vec<Complex32> = (0..n)
            .map(|i| {
                let t = i as f64 / fs;
                let a = 0.4 * (1.0 + 0.5 * (std::f64::consts::TAU * LINE_625 * t).sin());
                Complex32::from_polar(a as f32, (std::f64::consts::TAU * (1e6 * t).fract()) as f32) + Complex32::new(0.02 * noise.gauss(), 0.02 * noise.gauss())
            })
            .collect();
        assert!(report(&tone, fs, 1e6, 2e6).is_none());
        // FM with noise for its message, as wide as video
        let mut phase = 0.0f64;
        let mut m = 0.0f64;
        let wide: Vec<Complex32> = (0..n)
            .map(|_| {
                m = 0.97 * m + 0.03 * noise.gauss() as f64;
                phase = (phase + 3e6 * m / fs).fract();
                Complex32::from_polar(0.4, (std::f64::consts::TAU * phase) as f32)
            })
            .collect();
        assert!(report(&wide, fs, 0.0, 12e6).is_none());
        // DVB-T in an 8 MHz channel
        let p = crate::dvbt::synth::Params { mode: 1, constellation: 2, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 3, cell_id: None };
        let x = crate::dvbt::synth::signal(&p, 8.0, 0.1, 3);
        let y = crate::dvbt::synth::received(&x, 64e6 / 7.0, 1e3, 8.0, 0.04, 3);
        assert!(report(&y, 64e6 / 7.0, 0.0, 7.6e6).is_none());
    }
}
