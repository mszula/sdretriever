//! The picture and the sound of analogue video, live: broadcast TV in AM with a vestigial sideband, and video in FM (FPV
//! drones, wireless cameras, amateur TV). `video.rs` says what the signal is; here its lines are put under one another.
//!
//! The way of it:
//! - AM: the vision carrier is brought to 0 Hz and held in phase, and a filter with a slope across it (Nyquist's, as in
//!   any TV set) makes the two sidebands near it and the one farther out count the same. A game console's modulator sends
//!   both sidebands whole and its carrier's phase goes with the picture: there the envelope serves. FM: a discriminator,
//!   with de-emphasis when the sync's edges overshoot as pre-emphasis makes them.
//! - The line sync runs a flywheel: the edges of each sync pulse say how far off the line's start is, and move it a
//!   part of that way. The broad pulses of the field sync, two a line, tell the field's start, and whether it falls on
//!   a line's start or its middle, which is what interlaces the two fields.
//! - The level of the sync's tip and of blanking, line after line, give black and white.
//! - Colour is on a subcarrier, whose phase each line's burst gives. PAL turns V over every line, and the burst says
//!   which way; two lines together take phase errors out. NTSC does neither. SECAM shows in black and white.
//! - The sound is an FM carrier above the vision carrier, or a subcarrier in the FM's video.
//!
//! Nothing is kept: a picture is handed over once, and the next takes its place.

use std::collections::VecDeque;
use std::f64::consts::{PI, TAU};

use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::filter::lowpass;
use crate::video::{self, Report};

/// Pixels across a picture; the video's 5 MHz fill some 520.
pub const WIDTH: usize = 640;
/// How much of the signal is looked at to tell what it is, and after how long again when it was nothing.
const LOOK_S: f64 = 0.09;
const AGAIN_S: f64 = 0.3;
/// Samples worked on at a time: they stay in the processor's cache.
const BLOCK: usize = 4096;
/// The vision carrier's phase is corrected this often, samples: some 5 kHz of a loop at 10 MS/s, since a game console's
/// modulator wanders by kilohertz within a field.
const PLL_STEP: usize = 128;

/// The times of a line, µs from its sync's leading edge, and the levels, with blanking at 0 and white at 1.
struct Timing {
    sync: f64,
    burst: (f64, f64),
    active: (f64, f64),
    /// Blanking to white over the sync's depth.
    white: f32,
    /// The burst's amplitude.
    burst_level: f32,
    /// The first line of the picture, counted from the line the field sync starts in: of a field that starts with a
    /// line, and of one that starts in its middle.
    first: (i64, i64),
    /// Lines of the picture in a field.
    rows: usize,
    /// Whether the field that starts with a line has the picture's top line.
    top_first: bool,
}

const T625: Timing = Timing {
    sync: 4.7,
    burst: (5.6, 7.85),
    active: (10.5, 62.5),
    white: 0.7 / 0.3,
    burst_level: 0.15 / 0.7,
    first: (22, 23),
    rows: 288,
    top_first: true,
};
const T525: Timing = Timing {
    sync: 4.7,
    burst: (5.3, 7.8),
    active: (9.4, 62.05),
    white: 100.0 / 40.0,
    burst_level: 0.2,
    first: (19, 19),
    rows: 240,
    top_first: false,
};

/// One picture as it is shown: RGBA, `WIDTH` across, the pixels not square (the whole is 4:3).
pub struct Picture {
    pub height: usize,
    pub rgba: Vec<u8>,
    /// When its field began, s from the stream's start.
    pub at_s: f64,
}

/// How the reception goes.
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    /// What the signal is, once something was found.
    pub video: Option<Report>,
    /// The lines are in step.
    pub locked: bool,
    /// The colour system being shown: the burst is there and steady.
    pub colour: Option<&'static str>,
    /// The sound carrier's distance, MHz, and whether it is good enough to hear.
    pub sound_mhz: Option<f32>,
    pub sound: bool,
    /// White over the noise in the video, dB.
    pub snr_db: Option<f32>,
    pub pictures: u32,
    /// The signal needs more bandwidth than the radio gives for its colour (its sound).
    pub narrow: bool,
    pub seconds: f64,
}

/// Follows one signal of analogue video in a stream.
pub struct Listener {
    fs: f64,
    offset_hz: f64,
    width_hz: f64,
    /// Samples (bytes) waiting to be looked at, and how many to wait for.
    look: Vec<u8>,
    wait: usize,
    rx: Option<Receiver>,
    /// Samples taken in all.
    taken: u64,
    /// Samples since the lines were last in step.
    lost: u64,
    pub pictures: VecDeque<Picture>,
    /// Sound since it was last taken, ±1, one channel.
    pub sound: Vec<f32>,
    count: u32,
}

impl Listener {
    /// Video `offset_hz` from the centre of a stream at `fs`, and about `width_hz` wide.
    pub fn new(fs: f64, offset_hz: f64, width_hz: f64) -> Self {
        Self {
            fs,
            offset_hz,
            width_hz,
            look: Vec::new(),
            wait: (LOOK_S * fs) as usize,
            rx: None,
            taken: 0,
            lost: 0,
            pictures: VecDeque::new(),
            sound: Vec::new(),
            count: 0,
        }
    }

    pub fn push(&mut self, cs8: &[u8]) {
        if self.rx.is_none() {
            self.look.extend_from_slice(cs8);
            if self.look.len() / 2 < self.wait {
                return;
            }
            let look = std::mem::take(&mut self.look);
            let from = look.len() / 2 - self.wait.min((LOOK_S * self.fs) as usize);
            let iq = crate::filter::cs8_to_complex(&look[2 * from..]);
            match video::report(&iq, self.fs, self.offset_hz, self.width_hz) {
                Some(r) => {
                    let at = (self.taken + from as u64) as f64 / self.fs;
                    let both = r.modulation == "am" && both_sidebands(&iq, self.fs, &r);
                    self.rx = Some(Receiver::new(self.fs, r, both, at));
                    self.lost = 0;
                    self.feed(&look[2 * from..]);
                }
                None => self.wait = (AGAIN_S * self.fs) as usize,
            }
            self.taken += (look.len() / 2) as u64;
            return;
        }
        self.taken += (cs8.len() / 2) as u64;
        self.feed(cs8);
    }

    fn feed(&mut self, cs8: &[u8]) {
        let Some(rx) = &mut self.rx else { return };
        for b in cs8.chunks(2 * BLOCK) {
            rx.push(b, &mut self.pictures, &mut self.sound);
        }
        self.count += rx.made;
        rx.made = 0;
        self.lost = if rx.lines.locked() { 0 } else { self.lost + (cs8.len() / 2) as u64 };
        // out of step for long: another signal perhaps, or another carrier
        if self.lost as f64 > 1.0 * self.fs {
            self.rx = None;
            self.wait = (LOOK_S * self.fs) as usize;
        }
    }

    /// `samples` of the stream never came: the lines go on as if they had.
    pub fn skip(&mut self, samples: u64) {
        self.taken += samples;
        self.look.clear();
        if let Some(rx) = &mut self.rx {
            rx.skip(samples);
        }
    }

    /// When the sound that waits to be taken began, s from the stream's start.
    pub fn sound_at_s(&self) -> f64 {
        let Some(s) = self.rx.as_ref().and_then(|r| r.sound.as_ref()) else { return 0.0 };
        s.at_s + s.fir.next as f64 / self.fs - self.sound.len() as f64 / s.rate
    }

    pub fn sound_rate(&self) -> f64 {
        self.rx.as_ref().and_then(|r| r.sound.as_ref()).map_or(48_000.0, |s| s.rate)
    }

    pub fn status(&self) -> Status {
        let rx = self.rx.as_ref();
        let locked = rx.is_some_and(|r| r.lines.locked());
        Status {
            video: rx.map(|r| r.report.clone()),
            locked,
            colour: rx.and_then(|r| r.colour.as_ref()).filter(|c| locked && c.on()).map(|c| c.name),
            sound_mhz: rx.and_then(|r| r.sound.as_ref()).map(|s| s.mhz),
            sound: rx.and_then(|r| r.sound.as_ref()).is_some_and(|s| s.clear()),
            snr_db: rx.filter(|_| locked).and_then(|r| r.lines.snr_db()),
            pictures: self.count,
            narrow: rx.is_some_and(|r| r.colour.is_none() && !r.report.console),
            seconds: self.taken as f64 / self.fs,
        }
    }
}

/// Whether an AM signal has its lower sideband whole. The picture's lines make a comb about the carrier, which past
/// 1 MHz below it is there only if nothing filtered it off, as a broadcaster does.
fn both_sidebands(iq: &[Complex32], fs: f64, r: &Report) -> bool {
    let psd = video::Psd::of(iq, fs);
    let line = r.line_hz as f64;
    let comb = |side: f64| -> f64 {
        (64..115)
            .map(|k| {
                let at = |h: f64| psd.peak(r.carrier_offset_hz + side * h * line - 700.0, r.carrier_offset_hz + side * h * line + 700.0).map_or(0.0, |p| p.1);
                at(k as f64) - at(k as f64 + 0.5)
            })
            .sum()
    };
    let (below, above) = (comb(-1.0), comb(1.0));
    room_below(fs, r) > 1.9e6 && above > 0.0 && below > 0.3 * above
}

/// What the stream has below the vision carrier.
fn room_below(fs: f64, r: &Report) -> f64 {
    0.48 * fs + r.carrier_offset_hz
}

// ---------------------------------------------------------------- filters

/// Σ a·b, in eight lanes: a plain sum of floats keeps its order and so is never made of vectors.
#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let n = a.len().min(b.len()) & !7;
    for (x, y) in a[..n].chunks_exact(8).zip(b[..n].chunks_exact(8)) {
        for i in 0..8 {
            acc[i] += x[i] * y[i];
        }
    }
    let rest: f32 = a[n..].iter().zip(&b[n..]).map(|(x, y)| x * y).sum();
    acc.iter().sum::<f32>() + rest
}

/// Samples of the stream still needed: `re` alone for a real signal. Index 0 is sample `first`.
#[derive(Default)]
struct Buf {
    re: Vec<f32>,
    im: Vec<f32>,
    first: u64,
}

impl Buf {
    fn end(&self) -> u64 {
        self.first + self.re.len() as u64
    }

    fn drop_before(&mut self, n: u64) {
        let k = (n.saturating_sub(self.first) as usize).min(self.re.len());
        // moved rarely: a block's worth at a time
        if k >= BLOCK {
            self.re.drain(..k);
            if !self.im.is_empty() {
                self.im.drain(..k);
            }
            self.first += k as u64;
        }
    }
}

/// A FIR filter with complex taps, its output at every `step`th sample of the stream, in time with it (no delay).
struct Fir {
    /// The taps reversed, for a dot product with the samples in their order; a multiple of 8 of them.
    re: Vec<f32>,
    im: Vec<f32>,
    /// Samples needed before and after the output's own.
    half: usize,
    step: u64,
    /// The next output's sample.
    next: u64,
}

impl Fir {
    /// From the response at offsets -half..=half.
    fn new(g: &[Complex64], step: usize) -> Fir {
        let half = g.len() / 2;
        let pad = g.len().next_multiple_of(8);
        let (mut re, mut im) = (vec![0f32; pad], vec![0f32; pad]);
        for (i, c) in g.iter().rev().enumerate() {
            re[i] = c.re as f32;
            im[i] = c.im as f32;
        }
        Fir { re, im, half, step: step as u64, next: 0 }
    }

    /// A band `half_hz` either side of `centre_hz`; its output is to be turned back by `centre_hz`.
    fn band(fs: f64, centre_hz: f64, half_hz: f64, taps: usize, step: usize) -> Fir {
        let h = lowpass(taps, half_hz, fs);
        let c = (h.len() / 2) as f64;
        let g: Vec<Complex64> = h.iter().enumerate().map(|(i, &v)| Complex64::from_polar(v as f64, TAU * centre_hz / fs * (i as f64 - c))).collect();
        Fir::new(&g, step)
    }

    /// The first output that `b` has all the samples for.
    fn start(&mut self, b: &Buf) {
        let at = b.first + self.half as u64;
        self.next = self.next.max(at.next_multiple_of(self.step));
    }

    /// Where in `b` the next output's samples start, if they are all there.
    #[inline]
    fn window(&self, b: &Buf) -> Option<usize> {
        let from = (self.next - self.half as u64 - b.first) as usize;
        (from + self.re.len() <= b.re.len()).then_some(from)
    }

    /// The first sample still needed.
    fn needs(&self) -> u64 {
        self.next.saturating_sub(self.half as u64)
    }

    /// The real part of the output.
    fn real(&mut self, b: &Buf, out: &mut Vec<f32>) {
        let n = self.re.len();
        while let Some(i) = self.window(b) {
            let mut v = dot(&self.re, &b.re[i..i + n]);
            if !b.im.is_empty() {
                v -= dot(&self.im, &b.im[i..i + n]);
            }
            out.push(v);
            self.next += self.step;
        }
    }

    /// The size of the output.
    fn size(&mut self, b: &Buf, out: &mut Vec<f32>) {
        let n = self.re.len();
        while let Some(i) = self.window(b) {
            // a filter with real taps
            let (re, im) = (dot(&self.re, &b.re[i..i + n]), dot(&self.re, &b.im[i..i + n]));
            out.push((re * re + im * im).sqrt());
            self.next += self.step;
        }
    }

    /// The output turned back by `hz`, the band's centre.
    fn complex(&mut self, b: &Buf, hz_per_fs: f64, out: &mut Vec<Complex32>) {
        let n = self.re.len();
        let turn = Complex64::from_polar(1.0, -TAU * (hz_per_fs * self.step as f64).fract());
        let mut p = Complex64::from_polar(1.0, -TAU * (hz_per_fs * self.next as f64).fract());
        while let Some(i) = self.window(b) {
            let x = &b.re[i..i + n];
            let (mut re, mut im) = (dot(&self.re, x), dot(&self.im, x));
            if !b.im.is_empty() {
                let y = &b.im[i..i + n];
                re -= dot(&self.im, y);
                im += dot(&self.re, y);
            }
            out.push(Complex32::new(re, im) * Complex32::new(p.re as f32, p.im as f32));
            p *= turn;
            self.next += self.step;
        }
    }
}

/// The filter for the picture itself, from an AM signal: nothing below `-lo`, a slope across the carrier from there to
/// `lo`, everything up to `hi`.
fn vestigial(fs: f64, lo: f64, hi: f64, taps: usize) -> Vec<Complex64> {
    let half = (taps / 2) as i64;
    let steps = 1200;
    let df = (hi + lo) / steps as f64;
    (-half..=half)
        .map(|k| {
            let mut s = Complex64::default();
            for i in 0..steps {
                let f = -lo + (i as f64 + 0.5) * df;
                let gain = ((f + lo) / (2.0 * lo)).min(1.0);
                s += Complex64::from_polar(gain * df / fs, TAU * f / fs * k as f64);
            }
            let w = 0.54 + 0.46 * (PI * k as f64 / (half as f64 + 1.0)).cos();
            s * w
        })
        .collect()
}

/// The angle of (x, y) to 0.1°, without branches, so that the compiler makes vectors of it.
#[inline(always)]
fn angle(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let (lo, hi) = (ax.min(ay), ax.max(ay) + 1e-20);
    let a = lo / hi;
    let s = a * a;
    let r = ((-0.046_496_475 * s + 0.159_314_22) * s - 0.327_622_76) * s * a + a;
    let r = if ay > ax { std::f32::consts::FRAC_PI_2 - r } else { r };
    let r = if x < 0.0 { std::f32::consts::PI - r } else { r };
    if y < 0.0 { -r } else { r }
}

// ---------------------------------------------------------------- from the radio's samples to the video

/// The vision carrier brought to 0 Hz and held in phase.
struct Carrier {
    /// Turns a sample, and the phase now, in turns.
    step: f64,
    phase: f64,
    /// The radio's own line at the stream's centre, taken away.
    dc: Complex32,
}

impl Carrier {
    /// The block `x` turned, onto the end of `b`.
    fn turn(&mut self, cs8: &[u8], fs: f64, b: &mut Buf) {
        for piece in cs8.chunks(2 * PLL_STEP) {
            let n = piece.len() / 2;
            let (mut sr, mut si) = (0i32, 0i32);
            for p in piece.chunks_exact(2) {
                sr += p[0] as i8 as i32;
                si += p[1] as i8 as i32;
            }
            let mean = Complex32::new(sr as f32, si as f32) / (128.0 * n as f32);
            // over some 10 ms: narrower than the lines of the picture's own spectrum
            self.dc += (mean - self.dc) * (n as f32 / (0.01 * fs as f32)).min(1.0);
            let at = b.re.len();
            b.re.resize(at + n, 0.0);
            b.im.resize(at + n, 0.0);
            let (re, im) = (&mut b.re[at..], &mut b.im[at..]);
            const L: usize = 8;
            let (mut pr, mut pi) = ([0f32; L], [0f32; L]);
            for k in 0..L {
                let (s, c) = (-TAU * (self.phase + self.step * k as f64).fract()).sin_cos();
                (pr[k], pi[k]) = (c as f32, s as f32);
            }
            let (s, c) = (-TAU * (self.step * L as f64).fract()).sin_cos();
            let (tr, ti) = (c as f32, s as f32);
            for (k, p) in piece.chunks(2 * L).enumerate() {
                let m = p.len() / 2;
                let (or, oi) = (&mut re[k * L..k * L + m], &mut im[k * L..k * L + m]);
                for j in 0..m {
                    let (xr, xi) = (p[2 * j] as i8 as f32 / 128.0 - self.dc.re, p[2 * j + 1] as i8 as f32 / 128.0 - self.dc.im);
                    or[j] = xr * pr[j] - xi * pi[j];
                    oi[j] = xr * pi[j] + xi * pr[j];
                }
                for j in 0..L {
                    (pr[j], pi[j]) = (pr[j] * tr - pi[j] * ti, pr[j] * ti + pi[j] * tr);
                }
            }
            self.phase = (self.phase + self.step * n as f64).fract();
            // what is left of the carrier's phase: the video goes up and down about it and averages out
            let (sr, si): (f32, f32) = (re.iter().sum(), im.iter().sum());
            let e = angle(si, sr) as f64 / TAU;
            self.phase += 0.4 * e;
            self.step += 0.04 * e / n as f64;
        }
    }
}

/// The frequency of an FM signal.
struct Discriminator {
    last: Complex32,
    /// CCIR 405's pre-emphasis taken back: the filter's state, or none.
    deemphasis: Option<Deemphasis>,
}

/// (1 + s·short) / (1 + s·long), whose bilinear transform this is.
struct Deemphasis {
    b: (f32, f32),
    a: f32,
    x: f32,
    y: f32,
}

impl Deemphasis {
    fn new(fs: f64, lines: u16) -> Self {
        // CCIR 405: 10 log((1 + a f²) / (1 + b f²)), f in MHz
        let (a, b): (f64, f64) = if lines == 625 { (10.21, 0.408) } else { (5.63, 0.158) };
        let (long, short) = (a.sqrt() / TAU * 1e-6, b.sqrt() / TAU * 1e-6);
        let k = 2.0 * fs;
        let d = 1.0 + long * k;
        Self { b: (((1.0 + short * k) / d) as f32, ((1.0 - short * k) / d) as f32), a: ((1.0 - long * k) / d) as f32, x: 0.0, y: 0.0 }
    }

    fn run(&mut self, v: &mut [f32]) {
        for s in v {
            let y = self.b.0 * *s + self.b.1 * self.x - self.a * self.y;
            (self.x, self.y) = (*s, y);
            *s = y;
        }
    }
}

impl Discriminator {
    fn run(&mut self, cs8: &[u8], b: &mut Buf) {
        let n = cs8.len() / 2;
        let at = b.re.len();
        b.re.resize(at + n, 0.0);
        let mut out = &mut b.re[at..];
        let first = Complex32::new(cs8[0] as i8 as f32, cs8[1] as i8 as f32);
        let d = first * self.last.conj();
        out[0] = angle(d.im, d.re);
        out = &mut out[1..];
        for (o, p) in out.iter_mut().zip(cs8.windows(4).step_by(2)) {
            let (r0, i0, r1, i1) = (p[0] as i8 as f32, p[1] as i8 as f32, p[2] as i8 as f32, p[3] as i8 as f32);
            *o = angle(i1 * r0 - r1 * i0, r1 * r0 + i1 * i0);
        }
        self.last = Complex32::new(cs8[2 * n - 2] as i8 as f32, cs8[2 * n - 1] as i8 as f32);
        if let Some(d) = &mut self.deemphasis {
            d.run(&mut b.re[at..]);
        }
    }
}

enum Front {
    Am(Carrier),
    Fm(Discriminator),
}

/// Everything after the signal is known.
struct Receiver {
    report: Report,
    fs: f64,
    /// The video as it comes: about the vision carrier in AM, real in FM.
    buf: Buf,
    front: Front,
    /// The picture's brightness, sync downwards, a sample every `luma.step`.
    luma: Fir,
    /// The envelope is the video: both sidebands are there.
    both: bool,
    /// The colour subcarrier is kept out of the brightness.
    trapped: bool,
    bright: Vec<f32>,
    bright_first: u64,
    sign: f32,
    colour: Option<Colour>,
    sound: Option<Sound>,
    lines: Lines,
    fields: Fields,
    made: u32,
}

impl Receiver {
    fn new(fs: f64, report: Report, both: bool, at_s: f64) -> Receiver {
        let carrier = report.carrier_offset_hz;
        let am = report.modulation == "am";
        let front = if am {
            Front::Am(Carrier { step: carrier / fs, phase: 0.0, dc: Complex32::default() })
        } else {
            Front::Fm(Discriminator { last: Complex32::default(), deemphasis: None })
        };
        // what lies between the vision carrier and the stream's upper edge
        let room = if am { 0.48 * fs - carrier } else { 0.48 * fs };
        let kind = if report.field_hz < 55.0 { 625 } else { 525 };
        let colour = Colour::new(fs, &report, kind, room);
        let sound = report.sound_mhz.and_then(|mhz| Sound::new(fs, mhz, kind, room, at_s));
        let step = ((fs / 9e6).floor() as usize).max(1);
        let trapped = colour.is_some();
        let luma = Self::luma_filter(fs, &report, both, kind, room, trapped, step);
        let period = fs / report.line_hz as f64;
        let interlaced = !report.console;
        let halves = if interlaced { report.lines as i64 } else { 2 * report.lines as i64 };
        Receiver {
            // the sync is made to point down
            sign: if report.negative { -1.0 } else { 1.0 },
            fs,
            buf: Buf::default(),
            front,
            luma,
            both,
            trapped,
            bright: Vec::new(),
            bright_first: 0,
            colour,
            sound,
            lines: Lines::new(fs, period),
            fields: Fields::new(kind, halves, at_s),
            made: 0,
            report,
        }
    }

    /// Brightness up to 5 MHz (4.2 with 525 lines), or below the colour subcarrier when there is colour.
    fn luma_filter(fs: f64, r: &Report, both: bool, kind: u16, room: f64, trapped: bool, step: usize) -> Fir {
        let taps = (41.0 * fs / 1e7).round().max(17.0) as usize | 1;
        let top = match (kind, trapped) {
            (625, false) => 5.0e6,
            (625, true) => 3.5e6,
            (_, false) => 4.1e6,
            (_, true) => 2.8e6,
        };
        // the video is real and only `step`ped: what lies above half its rate would fold
        let hi = f64::min(top, room).min(0.47 * fs / step as f64);
        if both {
            Fir::band(fs, 0.0, hi.min(room_below(fs, r)), taps, step)
        } else if r.modulation == "am" {
            let lo = room_below(fs, r).clamp(0.05e6, 0.75e6);
            Fir::new(&vestigial(fs, lo, hi, taps), step)
        } else {
            Fir::band(fs, 0.0, hi, taps, step)
        }
    }

    fn push(&mut self, cs8: &[u8], pictures: &mut VecDeque<Picture>, sound: &mut Vec<f32>) {
        if cs8.len() < 2 {
            return;
        }
        match &mut self.front {
            Front::Am(c) => c.turn(cs8, self.fs, &mut self.buf),
            Front::Fm(d) => d.run(cs8, &mut self.buf),
        }
        let from = self.bright.len();
        if from == 0 {
            self.luma.start(&self.buf);
            self.bright_first = self.luma.next / self.luma.step;
        }
        if self.both {
            self.luma.size(&self.buf, &mut self.bright);
        } else {
            self.luma.real(&self.buf, &mut self.bright);
        }
        if self.sign < 0.0 {
            for v in &mut self.bright[from..] {
                *v = -*v;
            }
        }
        let mut needs = self.luma.needs();
        if let Some(c) = &mut self.colour {
            c.take(&self.buf);
            needs = needs.min(c.fir.needs());
        }
        if let Some(s) = &mut self.sound {
            s.take(&self.buf, sound);
            needs = needs.min(s.fir.needs());
        }
        self.buf.drop_before(needs);
        self.draw(pictures);
    }

    fn skip(&mut self, samples: u64) {
        // the lines stay in step over a short gap; where they are after it is counted from the stream's clock
        self.buf.first = self.buf.end() + samples;
        self.buf.re.clear();
        self.buf.im.clear();
        self.bright.clear();
        self.luma.start(&self.buf);
        if let Some(c) = &mut self.colour {
            c.base.clear();
            c.fir.start(&self.buf);
        }
        if let Some(s) = &mut self.sound {
            s.fir.start(&self.buf);
        }
        if let Front::Am(c) = &mut self.front {
            c.phase = (c.phase + c.step * samples as f64).fract();
        }
        let gone = self.lines.jump(self.buf.first as f64);
        self.fields.jump(gone);
    }

    /// The lines that are whole by now.
    fn draw(&mut self, pictures: &mut VecDeque<Picture>) {
        let us = self.fs / 1e6;
        let step = self.luma.step as f64;
        if !self.lines.found {
            let v = Video { v: &self.bright, first: self.bright_first, step };
            if !self.lines.search(&v, us) {
                // only the latest is of use
                let keep = (130.0 * self.lines.period / step) as usize;
                if self.bright.len() > keep {
                    let k = self.bright.len() - keep;
                    self.bright.drain(..k);
                    self.bright_first += k as u64;
                }
                return;
            }
            if let Front::Fm(d) = &mut self.front
                && d.deemphasis.is_none()
                && self.lines.overshoots(&v, us)
            {
                d.deemphasis = Some(Deemphasis::new(self.fs, self.report.lines.max(500)));
                // what is here still has its emphasis: begin again after it. The sound's carrier comes weaker, too
                self.lines.found = false;
                self.bright.clear();
                if let Some(s) = &mut self.sound {
                    (s.level, s.square, s.heard) = (0.0, 0.0, 0.0);
                }
                return;
            }
        }
        loop {
            let v = Video { v: &self.bright, first: self.bright_first, step };
            let end = v.end().min(self.colour.as_ref().map_or(f64::MAX, |c| c.end()));
            if self.lines.start + self.lines.period + 6.0 * us > end {
                break;
            }
            let t = self.fields.timing();
            let line = self.lines.next(&v, us, t);
            if !self.lines.found {
                break;
            }
            let colour = self.colour.as_mut().filter(|_| line.good).map(|c| c.burst(&line, t, us));
            if let Some(p) = self.fields.line(&line, &v, self.colour.as_ref().filter(|_| colour.is_some()), self.lines.levels(), us, self.fs) {
                pictures.push_back(p);
                self.made += 1;
                // nobody took them: only the newest are worth showing
                while pictures.len() > 4 {
                    pictures.pop_front();
                }
            }
        }
        // brightness is kept clear of the subcarrier while there is one, the wide filter comes back without it
        if let Some(c) = &self.colour
            && c.settled()
            && c.there() != self.trapped
        {
            self.trapped = c.there();
            let room = if self.report.modulation == "am" { 0.48 * self.fs - self.report.carrier_offset_hz } else { 0.48 * self.fs };
            let next = self.luma.next;
            self.luma = Self::luma_filter(self.fs, &self.report, self.both, self.fields.kind, room, self.trapped, self.luma.step as usize);
            self.luma.next = next;
        }
        let keep = ((self.lines.start - 8.0 * us) / step).max(0.0) as u64;
        let k = (keep.saturating_sub(self.bright_first) as usize).min(self.bright.len());
        if k > BLOCK {
            self.bright.drain(..k);
            self.bright_first += k as u64;
        }
        if let Some(c) = &mut self.colour {
            c.drop_before(self.lines.start - 8.0 * us);
        }
    }
}

// ---------------------------------------------------------------- lines

/// The brightness, by the stream's clock (samples of the radio).
struct Video<'a> {
    v: &'a [f32],
    first: u64,
    step: f64,
}

impl Video<'_> {
    fn end(&self) -> f64 {
        (self.first + self.v.len() as u64) as f64 * self.step
    }

    #[inline]
    fn index(&self, t: f64) -> f64 {
        t / self.step - self.first as f64
    }

    /// The mean from `a` to `b`, the samples at its ends counted for the part that is in it.
    fn mean(&self, a: f64, b: f64) -> f32 {
        let (a, b) = (self.index(a) + 0.5, self.index(b) + 0.5);
        if a < 0.0 || b as usize + 1 >= self.v.len() || b <= a {
            return 0.0;
        }
        let (i, j) = (a as usize, b as usize);
        if i == j {
            return self.v[i];
        }
        let mut s = self.v[i] as f64 * (i as f64 + 1.0 - a) + self.v[j] as f64 * (b - j as f64);
        s += self.v[i + 1..j].iter().map(|&v| v as f64).sum::<f64>();
        (s / (b - a)) as f32
    }
}

/// One line of the video.
struct Line {
    /// Its sync's leading edge.
    start: f64,
    /// The sync pulse was where it should be.
    good: bool,
    /// Blanking's level on it.
    blank: f32,
    /// Whether each half of the line is a broad pulse of the field sync.
    broad: [bool; 2],
}

/// The flywheel that the line sync runs.
struct Lines {
    found: bool,
    start: f64,
    period: f64,
    nominal: f64,
    /// The sync's tip and blanking.
    tip: f32,
    blank: f32,
    /// The share of lines whose sync was good, lately.
    good: f32,
    /// The noise's power in the tip.
    noise: f32,
}

/// Lines a search for the sync folds onto one another.
const SEARCH_LINES: usize = 100;

impl Lines {
    fn new(_fs: f64, period: f64) -> Lines {
        Lines { found: false, start: 0.0, period, nominal: period, tip: 0.0, blank: 1.0, good: 0.0, noise: 0.0 }
    }

    fn locked(&self) -> bool {
        self.found && self.good > 0.6
    }

    fn levels(&self) -> (f32, f32) {
        (self.tip, self.blank)
    }

    fn snr_db(&self) -> Option<f32> {
        let depth = self.blank - self.tip;
        (self.noise > 0.0 && depth > 0.0).then(|| 20.0 * (depth * T625.white / self.noise.sqrt()).log10())
    }

    /// Where the sync is: the lowest 4.7 µs of a hundred lines laid on one another.
    fn search(&mut self, v: &Video, us: f64) -> bool {
        const BINS: usize = 256;
        let n = (SEARCH_LINES as f64 * self.nominal / v.step) as usize;
        // some lines more: the vision carrier's phase takes its time first
        if v.v.len() < n + n / 4 {
            return false;
        }
        let from = v.v.len() - n;
        let t0 = (v.first + from as u64) as f64 * v.step;
        let (mut sum, mut count) = ([0f64; BINS], [0u32; BINS]);
        for (i, &s) in v.v[from..].iter().enumerate() {
            let k = ((i as f64 * v.step / self.nominal).fract() * BINS as f64) as usize % BINS;
            sum[k] += s as f64;
            count[k] += 1;
        }
        let q: Vec<f64> = sum.iter().zip(&count).map(|(s, &c)| s / c.max(1) as f64).collect();
        let bin = self.nominal / us / BINS as f64; // µs
        let wide = (4.7 / bin).round() as usize;
        let mean = |a: usize, n: usize| (0..n).map(|k| q[(a + k) % BINS]).sum::<f64>() / n as f64;
        let at = (0..BINS).min_by(|&a, &b| mean(a, wide).total_cmp(&mean(b, wide))).unwrap_or(0);
        self.tip = mean(at + 1, wide - 2) as f32;
        self.blank = mean(at + (6.0 / bin) as usize, (3.0 / bin) as usize) as f32;
        if self.blank <= self.tip {
            return false;
        }
        // from the first whole line here on
        self.period = self.nominal;
        self.start = t0 + at as f64 * bin * us;
        while self.start - 8.0 * us < v.first as f64 * v.step {
            self.start += self.period;
        }
        self.good = 0.7;
        self.noise = 0.0;
        self.found = true;
        true
    }

    /// Pre-emphasis lets the video shoot past the sync's tip by some four times its depth and come back in a tenth of
    /// a microsecond. The share that is left after the filter for brightness is about the depth itself.
    fn overshoots(&self, v: &Video, us: f64) -> bool {
        let (mut edge, mut flat, mut blank) = (0f64, 0f64, 0f64);
        for k in 0..60 {
            let s = self.start + k as f64 * self.period;
            // the lowest part of the edge, wherever the search put it to a third of a microsecond
            let low = (0..14).map(|i| s + (-0.7 + 0.1 * i as f64) * us).map(|t| v.mean(t, t + 0.2 * us)).fold(f32::MAX, f32::min);
            edge += low as f64;
            flat += v.mean(s + 2.0 * us, s + 4.0 * us) as f64;
            blank += v.mean(s + 8.2 * us, s + 9.2 * us) as f64;
        }
        flat - edge > 0.5 * (blank - flat)
    }

    /// The next line, and the flywheel moved on.
    fn next(&mut self, v: &Video, us: f64, t: &Timing) -> Line {
        let s = self.start;
        let depth = self.blank - self.tip;
        let mid = (self.blank + self.tip) / 2.0;
        // each half of the line: low for nearly all of it in the field sync
        let half = self.period / 2.0;
        let broad = [0.0, 1.0].map(|h| v.mean(s + h * half + 6.5 * us, s + h * half + 25.5 * us) < mid);
        // this line's own levels
        let tip = v.mean(s + 1.0 * us, s + (t.sync - 1.0) * us);
        let blank = v.mean(s + (t.burst.0 + 0.1) * us, s + (t.burst.1 + 0.9) * us);
        // against each other, since hum and other transmitters lift a line whole
        let good = !broad[0] && blank - tip > 0.4 * depth;
        let mut level = self.blank;
        if good {
            let mid = (blank + tip) / 2.0;
            level += 0.5 * (blank - self.blank);
            // the mean over a microsecond either side of an edge is halfway up when the edge is where it should be
            let e1 = (v.mean(s - us, s + us) - mid) / depth;
            let e2 = (mid - v.mean(s + (t.sync - 1.0) * us, s + (t.sync + 1.0) * us)) / depth;
            let e = ((e1 + e2) / 2.0).clamp(-0.5, 0.5) as f64 * 2.0 * us;
            self.start += 0.25 * e;
            self.period = (self.period + 0.008 * e).clamp(self.nominal * 0.995, self.nominal * 1.005);
            self.tip += 0.1 * (tip - self.tip);
            self.blank += 0.2 * (blank - self.blank);
            let (a, b) = (v.index(s + 1.0 * us).max(0.0) as usize, v.index(s + (t.sync - 1.0) * us).max(0.0) as usize);
            let var = v.v[a..b.min(v.v.len())].iter().map(|x| (x - tip).powi(2)).sum::<f32>() / (b - a).max(1) as f32;
            self.noise += 0.01 * (var - self.noise) + if self.noise == 0.0 { var } else { 0.0 };
        }
        if !broad[0] && !broad[1] {
            self.good += 0.01 * (good as u8 as f32 - self.good);
        }
        if self.good < 0.35 {
            self.found = false;
        }
        let line = Line { start: s, good, broad, blank: level };
        self.start += self.period;
        line
    }

    /// Over a gap to `t`: how many lines were in it.
    fn jump(&mut self, t: f64) -> i64 {
        if !self.found || t <= self.start {
            return 0;
        }
        let n = ((t - self.start) / self.period).ceil() as i64 + 1;
        self.start += n as f64 * self.period;
        n
    }
}

// ---------------------------------------------------------------- colour

/// The colour of the lines, off their subcarrier.
struct Colour {
    name: &'static str,
    /// PAL and its kin turn V over every line.
    pal: bool,
    fir: Fir,
    /// The subcarrier's distance, over the stream's rate.
    hz_per_fs: f64,
    base: VecDeque<Complex32>,
    base_first: u64,
    /// The subcarrier's phase against ours at this line, and how it moves from one line to the next.
    phase: f64,
    drift: f64,
    /// Which way V is on this line, and how sure that is.
    up: bool,
    sure: i32,
    /// The burst's level, how steady its phase is (1 for a steady one), and the level of anything at all in its place.
    level: f32,
    steady: Complex32,
    power: f32,
    seen: u32,
}

impl Colour {
    fn new(fs: f64, r: &Report, kind: u16, room: f64) -> Option<Colour> {
        // without a subcarrier in the spectrum the bursts may still show
        let name = r.colour.unwrap_or(if kind == 625 { "PAL" } else { "NTSC" });
        let hz = match name {
            "PAL" => video::PAL_HZ,
            "NTSC" => video::NTSC_HZ,
            "PAL-M" => video::PAL_M_HZ,
            _ => video::PAL_N_HZ,
        };
        // the station's clock and the radio's: the lines come from the same one as the subcarrier
        let hz = hz * r.line_hz as f64 / video::nominal_line(r.line_hz as f64);
        if hz + 0.5e6 > room {
            return None;
        }
        let taps = (49.0 * fs / 1e7).round() as usize | 1;
        let step = ((fs / 2.4e6).floor() as usize).max(1);
        let mut fir = Fir::band(fs, hz, 0.7e6, taps, step);
        fir.next = 0;
        Some(Colour {
            name,
            pal: name != "NTSC",
            fir,
            hz_per_fs: hz / fs,
            base: VecDeque::new(),
            base_first: 0,
            phase: 0.0,
            drift: 0.0,
            up: true,
            sure: 0,
            level: 0.0,
            steady: Complex32::default(),
            power: 0.0,
            seen: 0,
        })
    }

    fn take(&mut self, b: &Buf) {
        if self.base.is_empty() {
            self.fir.start(b);
            self.base_first = self.fir.next / self.fir.step;
        }
        let mut out = Vec::with_capacity(BLOCK);
        self.fir.complex(b, self.hz_per_fs, &mut out);
        self.base.extend(out);
    }

    fn end(&self) -> f64 {
        (self.base_first + self.base.len() as u64) as f64 * self.fir.step as f64
    }

    fn drop_before(&mut self, t: f64) {
        let keep = (t / self.fir.step as f64).max(0.0) as u64;
        let k = (keep.saturating_sub(self.base_first) as usize).min(self.base.len());
        self.base.drain(..k);
        self.base_first += k as u64;
    }

    /// The bursts are steady enough to colour the picture by.
    fn on(&self) -> bool {
        self.seen > 200 && self.steady.norm() > 0.6
    }

    fn settled(&self) -> bool {
        self.seen > 400
    }

    /// Something is on the subcarrier, be it SECAM's.
    fn there(&self) -> bool {
        self.on() || self.power > 0.004
    }

    /// Reads the line's burst: U + jV of the subcarrier is `phase` off after it.
    fn burst(&mut self, line: &Line, t: &Timing, us: f64) {
        let step = self.fir.step as f64;
        let (a, b) = (line.start + (t.burst.0 + 0.3) * us, line.start + (t.burst.1 - 0.2) * us);
        let (i, j) = ((a / step).ceil() as i64 - self.base_first as i64, (b / step).floor() as i64 - self.base_first as i64);
        self.phase += self.drift;
        self.up = !self.up;
        if i < 0 || j <= i || j as usize >= self.base.len() {
            return;
        }
        let z = self.base.range(i as usize..=j as usize).sum::<Complex32>() / (j - i + 1) as f32;
        // sin is the U axis and cos the V axis: j(V - jU) = U + jV
        let z = Complex32::new(-z.im, z.re);
        let turned = z * Complex32::from_polar(1.0, -self.phase as f32);
        if self.pal && self.level > 0.0 {
            // V's sign as this burst has it, against the one expected
            let up = turned.im > 0.0;
            self.sure = if up == self.up { (self.sure + 1).min(20) } else { self.sure - 1 };
            if self.sure < 0 {
                (self.up, self.sure) = (up, 0);
            }
        }
        let expected = if !self.pal { PI } else if self.up { 0.75 * PI } else { -0.75 * PI };
        let off = turned * Complex32::from_polar(1.0, -expected as f32);
        let e = angle(off.im, off.re) as f64;
        self.phase = (self.phase + 0.12 * e).rem_euclid(TAU);
        self.drift = (self.drift + 0.004 * e).clamp(-0.5, 0.5);
        let n = off.norm();
        self.level += 0.03 * (n - self.level);
        self.steady += (off / n.max(1e-12) - self.steady) * 0.01;
        self.seen += 1;
    }

    /// The line's U and V into `u` and `v`, half as many as the picture has pixels across.
    fn draw(&self, line: &Line, t: &Timing, us: f64, u: &mut [f32], v: &mut [f32]) {
        let step = self.fir.step as f64;
        let gain = t.burst_level / self.level.max(1e-9);
        // U + jV: the turn into it and back by the phase in one, V the right way up
        let turn = Complex32::from_polar(gain, (PI / 2.0 - self.phase) as f32);
        let flip = if self.pal && !self.up { -1.0 } else { 1.0 };
        let n = u.len();
        let from = (line.start + t.active.0 * us) / step - self.base_first as f64;
        let per = (t.active.1 - t.active.0) * us / step / n as f64;
        for k in 0..n {
            let x = from + (k as f64 + 0.5) * per;
            let i = x as usize;
            let (Some(a), Some(b)) = (self.base.get(i), self.base.get(i + 1)) else { break };
            let z = (a + (b - a) * (x - i as f64) as f32) * turn;
            u[k] = z.re;
            v[k] = z.im * flip;
        }
    }
}

// ---------------------------------------------------------------- fields

/// Brightness, and U and V at half as many pixels, of one field.
#[derive(Clone)]
struct Planes {
    y: Vec<f32>,
    u: Vec<f32>,
    v: Vec<f32>,
    /// Its rows are the picture's 1st, 3rd…
    top: bool,
    drawn: usize,
}

const HALF: usize = WIDTH / 2;

impl Planes {
    fn new(rows: usize) -> Planes {
        Planes { y: vec![0.0; rows * WIDTH], u: vec![0.0; rows * HALF], v: vec![0.0; rows * HALF], top: true, drawn: 0 }
    }
}

struct Fields {
    /// 625 or 525.
    kind: u16,
    /// Half-lines counted since the start, this line's first.
    half: i64,
    /// Half-lines a field has, and the one the field now drawn began at.
    per_field: i64,
    began: Option<i64>,
    /// How sure the field's start is, and the start the sync last showed.
    sure: i32,
    seen: Option<i64>,
    other: i64,
    /// Broad pulses in a row just before.
    run: i64,
    now: Planes,
    before: Planes,
    before2: Planes,
    /// The line before this one's U and V.
    last_uv: (Vec<f32>, Vec<f32>),
    began_s: f64,
    from_s: f64,
}

impl Fields {
    fn new(kind: u16, per_field: i64, from_s: f64) -> Fields {
        let rows = if kind == 625 { T625.rows } else { T525.rows };
        Fields {
            kind,
            half: 0,
            per_field,
            began: None,
            sure: 0,
            seen: None,
            other: 0,
            run: 0,
            now: Planes::new(rows),
            before: Planes::new(rows),
            before2: Planes::new(rows),
            last_uv: (vec![0.0; HALF], vec![0.0; HALF]),
            began_s: from_s,
            from_s,
        }
    }

    fn timing(&self) -> &'static Timing {
        if self.kind == 625 { &T625 } else { &T525 }
    }

    fn jump(&mut self, lines: i64) {
        self.half += 2 * lines;
        self.run = 0;
        if let Some(b) = &mut self.began {
            while self.half >= *b + self.per_field {
                *b += self.per_field;
            }
        }
    }

    /// The sync shows a field's start at half-line `at`.
    fn sync(&mut self, at: i64) {
        // a console's fields, or a camera's without interlace: another count, but the same one time after time
        if let Some(s) = self.seen {
            let n = at - s;
            if n != self.per_field && (n - self.per_field).abs() <= 8 {
                self.other = if n % 2 == 0 { self.other + 1 } else { 0 };
                if self.other >= 4 {
                    (self.per_field, self.other) = (n, 0);
                }
            } else {
                self.other = 0;
            }
        }
        self.seen = Some(at);
        match self.began {
            // this one or, when the flywheel is a little behind, the next
            Some(b) if at == b || at == b + self.per_field => self.sure = (self.sure + 1).min(6),
            Some(_) if self.sure > 0 => self.sure -= 1,
            _ => (self.began, self.sure) = (Some(at), 1),
        }
    }

    /// Takes the next line, and gives the picture that is finished with it.
    fn line(&mut self, line: &Line, v: &Video, colour: Option<&Colour>, (tip, blank): (f32, f32), us: f64, fs: f64) -> Option<Picture> {
        for (k, &b) in line.broad.iter().enumerate() {
            let at = self.half + k as i64;
            self.run = if b { self.run + 1 } else { 0 };
            if self.run == 3 {
                self.sync(at - 2);
            }
        }
        let mut done = None;
        if let Some(b) = self.began
            && self.half + 1 >= b + self.per_field
        {
            done = self.finish();
            self.began = Some(b + self.per_field);
            self.began_s = self.from_s + line.start / fs;
        }
        if let Some(b) = self.began {
            let t = self.timing();
            let odd = (b - self.half).rem_euclid(2) == 1;
            let (index, first) = if odd { ((self.half - b + 1) / 2, t.first.1) } else { ((self.half - b) / 2, t.first.0) };
            self.now.top = odd != t.top_first;
            let k = index - first;
            // the line before the picture's first is wanted for its colour
            if (-1..t.rows as i64).contains(&k) {
                self.draw(k, line, v, colour, tip, blank, us);
            }
        }
        self.half += 2;
        done
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, row: i64, line: &Line, v: &Video, colour: Option<&Colour>, tip: f32, blank: f32, us: f64) {
        let t = self.timing();
        let (mut u, mut w) = ([0f32; HALF], [0f32; HALF]);
        let tint = colour.filter(|c| c.on());
        if let Some(c) = tint {
            c.draw(line, t, us, &mut u, &mut w);
        }
        if row >= 0 {
            let r = row as usize;
            let (nu, nv) = (&mut self.now.u[r * HALF..(r + 1) * HALF], &mut self.now.v[r * HALF..(r + 1) * HALF]);
            if tint.is_some_and(|c| c.pal) {
                // with the line before: a phase error turns the two opposite ways, and goes
                for k in 0..HALF {
                    nu[k] = (u[k] + self.last_uv.0[k]) / 2.0;
                    nv[k] = (w[k] + self.last_uv.1[k]) / 2.0;
                }
            } else {
                nu.copy_from_slice(&u);
                nv.copy_from_slice(&w);
            }
            let scale = 1.0 / ((blank - tip) * t.white).max(1e-9);
            let out = &mut self.now.y[r * WIDTH..(r + 1) * WIDTH];
            let per = (t.active.1 - t.active.0) * us / v.step / WIDTH as f64;
            let from = v.index(line.start + t.active.0 * us) + 0.5 * per;
            for (k, o) in out.iter_mut().enumerate() {
                let x = from + k as f64 * per;
                let i = x as usize;
                // a cubic through the four samples about it
                let Some(&[a, b, c, d]) = v.v.get(i.wrapping_sub(1)..i + 3).and_then(|s| <&[f32; 4]>::try_from(s).ok()) else { break };
                let f = (x - i as f64) as f32;
                let y = b + 0.5 * f * (c - a + f * (2.0 * a - 5.0 * b + 4.0 * c - d + f * (3.0 * (b - c) + d - a)));
                *o = (y - line.blank) * scale;
            }
            self.now.drawn += 1;
        }
        self.last_uv.0.copy_from_slice(&u);
        self.last_uv.1.copy_from_slice(&w);
    }

    /// The picture of the field just drawn, the rows between its own filled in.
    fn finish(&mut self) -> Option<Picture> {
        let rows = self.timing().rows;
        let whole = self.now.drawn * 4 > rows * 3;
        let interlaced = self.per_field % 2 == 1;
        let picture = whole.then(|| {
            let height = if interlaced { 2 * rows } else { rows };
            let mut rgba = vec![255u8; height * WIDTH * 4];
            let own = !self.now.top as usize;
            let mut between = [0f32; WIDTH];
            for r in 0..rows {
                let y = &self.now.y[r * WIDTH..(r + 1) * WIDTH];
                let (u, v) = (&self.now.u[r * HALF..(r + 1) * HALF], &self.now.v[r * HALF..(r + 1) * HALF]);
                if !interlaced {
                    paint(y, u, v, &mut rgba[r * WIDTH * 4..(r + 1) * WIDTH * 4]);
                    continue;
                }
                let at = (2 * r + own) * WIDTH * 4;
                paint(y, u, v, &mut rgba[at..at + WIDTH * 4]);
                // the row after this one (before it, in the field that has the lower rows' place), from the field before
                // where nothing moved, and from the rows above and below where it did
                let (r2, other) = if self.now.top { ((r + 1).min(rows - 1), 2 * r + 1) } else { (r.saturating_sub(1), 2 * r) };
                self.between(r, r2, &mut between);
                let at = other * WIDTH * 4;
                paint(&between, u, v, &mut rgba[at..at + WIDTH * 4]);
            }
            Picture { height, rgba, at_s: self.began_s }
        });
        std::mem::swap(&mut self.before2, &mut self.before);
        std::mem::swap(&mut self.before, &mut self.now);
        self.now.drawn = 0;
        picture
    }

    fn between(&self, r: usize, r2: usize, out: &mut [f32; WIDTH]) {
        let row = |p: &'_ Planes, r: usize| -> std::ops::Range<usize> { let _ = p; r * WIDTH..(r + 1) * WIDTH };
        let (a, b) = (&self.now.y[row(&self.now, r)], &self.now.y[row(&self.now, r2)]);
        let (a2, b2) = (&self.before2.y[row(&self.before2, r)], &self.before2.y[row(&self.before2, r2)]);
        let c = &self.before.y[row(&self.before, r)];
        for k in 0..WIDTH {
            let moved = (a[k] - a2[k]).abs().max((b[k] - b2[k]).abs());
            let m = ((moved - 0.06) * 12.0).clamp(0.0, 1.0);
            out[k] = c[k] + m * ((a[k] + b[k]) / 2.0 - c[k]);
        }
    }
}

/// A row in RGB.
fn paint(y: &[f32], u: &[f32], v: &[f32], out: &mut [u8]) {
    let px = |x: f32| (x * 255.0 + 0.5) as u8; // a cast stops at 0 and 255
    for (k, o) in out.chunks_exact_mut(4).enumerate() {
        let (y, u, v) = (y[k], u[k / 2], v[k / 2]);
        o[0] = px(y + 1.140 * v);
        o[1] = px(y - 0.395 * u - 0.581 * v);
        o[2] = px(y + 2.032 * u);
    }
}

// ---------------------------------------------------------------- sound

/// The FM sound beside the picture, in one channel.
struct Sound {
    mhz: f32,
    fir: Fir,
    hz_per_fs: f64,
    /// The rate after the first filter.
    fs1: f64,
    pub rate: f64,
    last: Complex32,
    /// De-emphasis: 50 µs, with 525 lines 75 µs.
    a: f32,
    y: f32,
    low: crate::filter::RealDecimator,
    /// The carrier's level and its spread: noise spreads, FM does not.
    level: f32,
    square: f32,
    heard: f32,
    gain: f32,
    base: Vec<Complex32>,
    /// Where the receiver's own clock began in the stream, s.
    at_s: f64,
}

impl Sound {
    fn new(fs: f64, mhz: f32, kind: u16, room: f64, at_s: f64) -> Option<Sound> {
        let hz = mhz as f64 * 1e6;
        if hz + 0.1e6 > room {
            return None;
        }
        let step = (fs / 5e5).round() as usize;
        let fs1 = fs / step as f64;
        let down = (fs1 / 48e3).round() as usize;
        // ±50 kHz (±25 with 525 lines) and the sound's own 15 kHz
        let half = if kind == 625 { 110e3 } else { 80e3 };
        let taps = (160.0 * fs / 1e7).round() as usize | 1;
        let (tau, deviation) = if kind == 625 { (50e-6, 50e3) } else { (75e-6, 25e3) };
        Some(Sound {
            mhz,
            fir: Fir::band(fs, hz, half, taps, step),
            hz_per_fs: hz / fs,
            fs1,
            rate: fs1 / down as f64,
            last: Complex32::default(),
            a: (1.0 - (-1.0 / (tau * fs1)).exp()) as f32,
            y: 0.0,
            low: crate::filter::RealDecimator::new(lowpass(81, 15e3, fs1), down),
            level: 0.0,
            square: 0.0,
            heard: 0.0,
            gain: (fs1 / TAU / deviation) as f32,
            base: Vec::new(),
            at_s,
        })
    }

    /// A carrier, and not noise in its place.
    fn clear(&self) -> bool {
        let m = self.level * self.level;
        m > 0.0 && (self.square - m) / m < 0.06
    }

    fn take(&mut self, b: &Buf, out: &mut Vec<f32>) {
        if self.fir.next == 0 {
            self.fir.start(b);
        }
        self.base.clear();
        self.fir.complex(b, self.hz_per_fs, &mut self.base);
        let slow = (1.0 / (0.05 * self.fs1)) as f32;
        let mut audio = Vec::with_capacity(self.base.len());
        for &z in &self.base {
            let d = z * self.last.conj();
            self.last = z;
            let n = z.norm();
            // a plain mean at first
            self.heard += 1.0;
            let k = slow.max(1.0 / self.heard);
            self.level += k * (n - self.level);
            self.square += k * (n * n - self.square);
            self.y += self.a * (angle(d.im, d.re) * self.gain - self.y);
            audio.push(self.y);
        }
        let at = out.len();
        self.low.process(&audio, out);
        // a receiver without a carrier roars
        if !self.clear() {
            out[at..].fill(0.0);
        }
        for v in &mut out[at..] {
            *v = v.clamp(-1.0, 1.0);
        }
    }
}

// ---------------------------------------------------------------- synthesis (tests and the demo)

pub mod synth {
    use super::*;
    use crate::filter::{convolve_same, taps_for};
    use crate::video::synth::Noise;

    /// The colour of the picture at x and y (0 to 1, from the top left) at a time, s: red, green and blue, 0 to 1.
    pub type Scene<'a> = &'a dyn Fn(f64, f64, f64) -> [f64; 3];

    /// A colour system: lines, the subcarrier (Hz), whether V turns over every line.
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum System {
        Pal,
        Ntsc,
        /// 625 lines in black and white.
        Mono,
    }

    impl System {
        fn lines(self) -> i64 {
            if self == System::Ntsc { 525 } else { 625 }
        }
        pub fn line_hz(self) -> f64 {
            if self == System::Ntsc { 15_734.264 } else { 15_625.0 }
        }
        /// How long until the whole signal, its colour too, comes round to where it was, s: 4 fields or 8.
        pub fn round_s(self) -> f64 {
            2.0 * self.lines() as f64 / self.line_hz() * if self == System::Ntsc { 1.0 } else { 2.0 }
        }
    }

    /// Brightness and colour differences (Y, U, V, white at 1).
    fn yuv([r, g, b]: [f64; 3]) -> (f64, f64, f64) {
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        (y, 0.493 * (b - y), 0.877 * (r - y))
    }

    /// The composite video at `t` by the station's clock: blanking at 0, white at 1, the sync's tip at -0.43 (-0.4).
    pub fn composite(t: f64, system: System, scene: Scene) -> f64 {
        let (n, fh) = (system.lines(), system.line_hz());
        let k = if n == 625 { &T625 } else { &T525 };
        let us = 1e6 / fh;
        let tip = -1.0 / k.white as f64;
        let halves = t * fh * 2.0;
        // half-lines from the start of the frame's first field sync
        let half = (halves.floor() as i64).rem_euclid(2 * n);
        let in_half = halves.fract() * us / 2.0;
        // six pulses (five with 625 lines) of each kind: equalizing before the broad ones and after them
        let m = if n == 625 { 5 } else { 6 };
        let from = half.rem_euclid(n);
        if from < m {
            return if in_half < us / 2.0 - 4.7 { tip } else { 0.0 };
        }
        if from < 2 * m || from >= n - m {
            return if in_half < 2.35 { tip } else { 0.0 };
        }
        let line = half / 2;
        let pos = (t * fh).fract() * us;
        if pos < k.sync {
            return tip;
        }
        // the subcarrier runs on from line to line; PAL's V turns over on every other line since the start of time
        let fsc = if system == System::Ntsc { video::NTSC_HZ } else { video::PAL_HZ };
        let w = TAU * (fsc * t).fract();
        let up = if system == System::Pal && ((t * fh).floor() as i64).rem_euclid(2) == 1 { -1.0 } else { 1.0 };
        if (k.burst.0..k.burst.1).contains(&pos) {
            let a = k.burst_level as f64;
            return match system {
                System::Pal => a * std::f64::consts::FRAC_1_SQRT_2 * (-w.sin() + up * w.cos()),
                System::Ntsc => -a * w.sin(),
                System::Mono => 0.0,
            };
        }
        // the first field starts with a line, the second in the middle of one
        let second = half >= n;
        let (index, first) = if second { (line - n / 2, k.first.1) } else { (line, k.first.0) };
        let row = index - first;
        let x = (pos - k.active.0) / (k.active.1 - k.active.0);
        if !(0..k.rows as i64).contains(&row) || !(0.0..1.0).contains(&x) {
            return 0.0;
        }
        let low = second == k.top_first;
        let y = (2 * row + low as i64) as f64 + 0.5;
        let (y, u, v) = yuv(scene(x, y / (2 * k.rows) as f64, t));
        if system == System::Mono { y } else { y + u * w.sin() + up * v * w.cos() }
    }

    /// Eight colour bars over a grey ramp, and a white square that goes round.
    pub fn bars(x: f64, y: f64, t: f64) -> [f64; 3] {
        let (sx, sy) = (0.5 + 0.35 * (TAU * t).cos(), 0.82 + 0.08 * (TAU * t).sin());
        if (x - sx).abs() < 0.04 && (y - sy).abs() < 0.05 {
            return [1.0; 3];
        }
        if y < 0.6 {
            let bar = 7 - ((x * 8.0) as usize).min(7);
            return [(bar >> 1 & 1) as f64 * 0.75, (bar >> 2 & 1) as f64 * 0.75, (bar & 1) as f64 * 0.75];
        }
        [x * 0.7; 3]
    }

    /// What a transmitter sends and how it arrives.
    pub struct Path {
        /// The vision carrier, or the middle of the FM signal, from the stream's centre.
        pub offset_hz: f64,
        /// The station's clock against the radio's.
        pub drift: f64,
        /// The noise's deviation, against 0.5 for the signal at its strongest.
        pub sigma: f32,
        pub seed: u64,
    }

    /// The sound: a tone in FM.
    fn tone(t: f64, mhz: f64, deviation: f64, hz: f64) -> f64 {
        mhz * 1e6 * t - deviation / (TAU * hz) * (TAU * hz * t).cos()
    }

    /// Broadcast TV: AM with negative modulation and a vestigial lower sideband, the sound 13 dB down.
    pub fn am(fs: f64, seconds: f64, system: System, sound_mhz: f64, scene: Scene, p: &Path) -> Vec<Complex32> {
        let n = (fs * seconds) as usize;
        let clock = |i: usize| (0.0123 + i as f64 / fs) * (1.0 + p.drift);
        let a: Vec<Complex32> = (0..n)
            .map(|i| {
                let v = composite(clock(i), system, scene);
                Complex32::new(if v < 0.0 { 0.75 - 0.25 * v / 0.43 } else { 0.75 - 0.63 * v } as f32, 0.0)
            })
            .collect();
        let hi = (if system == System::Ntsc { 4.2e6 } else { 5.0e6f64 }).min(fs * 0.48 - p.offset_hz);
        let (lo, mid) = (-0.95e6, (hi - 0.95e6) / 2.0);
        let g: Vec<Complex64> = {
            let h = lowpass(taps_for(161, 1e7, fs), (hi - lo) / 2.0, fs);
            let c = (h.len() / 2) as f64;
            h.iter().enumerate().map(|(i, &v)| Complex64::from_polar(v as f64, TAU * mid / fs * (i as f64 - c))).collect()
        };
        let (re, im): (Vec<f32>, Vec<f32>) = g.iter().map(|c| (c.re as f32, c.im as f32)).unzip();
        let (yr, yi) = (convolve_same(&a, &re), convolve_same(&a, &im));
        let mut noise = Noise(p.seed);
        let deviation = if system == System::Ntsc { 25e3 } else { 50e3 };
        (0..n)
            .map(|i| {
                let t = i as f64 / fs;
                let v = Complex32::new(yr[i].re, yi[i].re);
                let at = p.offset_hz + sound_mhz * 1e6;
                let s = if sound_mhz > 0.0 && at < fs * 0.48 {
                    Complex32::from_polar(0.22, (TAU * tone(clock(i), sound_mhz, 0.6 * deviation, 1e3).fract()) as f32)
                } else {
                    Complex32::default()
                };
                let turn = Complex32::from_polar(0.5, (TAU * (p.offset_hz * t).fract()) as f32);
                (v + s) * turn + Complex32::new(noise.gauss(), noise.gauss()) * p.sigma
            })
            .collect()
    }

    /// Video in FM, `deviation_hz` from the sync's tip to white, with CCIR 405's pre-emphasis or without.
    #[allow(clippy::too_many_arguments)]
    pub fn fm(fs: f64, seconds: f64, system: System, sound_mhz: f64, deviation_hz: f64, emphasis: bool, scene: Scene, p: &Path) -> Vec<Complex32> {
        let n = (fs * seconds) as usize;
        let clock = |i: usize| (0.0077 + i as f64 / fs) * (1.0 + p.drift);
        let video: Vec<f32> = (0..n).map(|i| composite(clock(i), system, scene) as f32 - 0.2).collect();
        // the sound's subcarrier wants the place above 5.5 MHz for itself
        let mut video: Vec<f64> = crate::filter::convolve_same_real(&video, &lowpass(taps_for(61, 2e7, fs), 5.2e6, fs)).into_iter().map(f64::from).collect();
        if emphasis {
            // the receiver's filter turned about
            let d = Deemphasis::new(fs, system.lines() as u16);
            let (b0, b1, a) = (d.b.0 as f64, d.b.1 as f64, d.a as f64);
            let (mut x, mut y) = (0.0, 0.0);
            // CCIR 405 leaves 1.5 MHz as it is: low frequencies go out at a quarter or so
            for v in &mut video {
                let o = (*v + a * x - b1 * y) / b0;
                (x, y) = (*v, o);
                *v = o * 0.28;
            }
        }
        let mut noise = Noise(p.seed);
        let mut phase = 0.0f64;
        video
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let sound = if sound_mhz > 0.0 { 0.08 * (TAU * tone(clock(i), sound_mhz, 30e3, 1e3).fract()).cos() } else { 0.0 };
                phase = (phase + (p.offset_hz + deviation_hz / 1.4 * (v + sound)) / fs).fract();
                Complex32::from_polar(0.5, (TAU * phase) as f32) + Complex32::new(noise.gauss(), noise.gauss()) * p.sigma
            })
            .collect()
    }

    /// Longest stretch after which the whole of a PAL signal comes round, colour and sound included: four pictures.
    const ROUND_S: f64 = 0.16;

    /// A test card: bars, a grid, a circle and a ramp.
    fn card(x: f64, y: f64, _: f64) -> [f64; 3] {
        let (dx, dy) = ((x - 0.5) * 4.0 / 3.0, y - 0.5);
        let r = (dx * dx + dy * dy).sqrt();
        if (r - 0.44).abs() < 0.006 {
            return [0.95; 3];
        }
        if r < 0.44 {
            return match y {
                y if y < 0.2 => [0.95; 3],
                y if y < 0.55 => bars(((x - 0.17) / 0.66).clamp(0.0, 0.999), 0.3, 0.0),
                // finer and finer stripes, up to 3 MHz
                y if y < 0.7 => [0.45 + 0.4 * (TAU * 156.0 * (x - 0.17).powi(2) / 0.66).cos(); 3],
                y if y < 0.82 => [((x - 0.17) / 0.66 * 6.0).floor().clamp(0.0, 5.0) / 5.0 * 0.9; 3],
                _ => [0.05; 3],
            };
        }
        let line = |v: f64, step: f64, wide: f64| (v / step).fract() * step < wide;
        if line(dx + 0.75, 1.0 / 12.0, 0.005) || line(y, 1.0 / 12.0, 0.005) { [0.9; 3] } else { [0.35; 3] }
    }

    /// What the demo's drone sees above the horizon and under it, a cross in the middle of both.
    fn cross(x: f64, y: f64) -> bool {
        let (dx, dy) = (((x - 0.5) * 4.0 / 3.0).abs(), (y - 0.5).abs());
        (dy < 0.004 && (0.015..0.06).contains(&dx)) || (dx < 0.004 && (0.015..0.06).contains(&dy))
    }

    fn sky(x: f64, y: f64, _: f64) -> [f64; 3] {
        if cross(x, y) { [1.0; 3] } else { [0.25 + 0.45 * y, 0.45 + 0.4 * y, 0.85] }
    }

    fn ground(x: f64, y: f64, _: f64) -> [f64; 3] {
        if cross(x, y) {
            return [1.0; 3];
        }
        // fields of different greens, nearer ones larger
        let (row, col) = ((8.0 / (y + 0.25)).floor(), ((x - 0.5) / (y + 0.15) * 3.0).floor());
        let shade = ((row * 12.9898 + col * 78.233).sin() * 43758.5453).fract().abs();
        [0.18 + 0.25 * shade, 0.32 + 0.2 * shade, 0.12 + 0.08 * shade]
    }

    /// The demo's transmitters, which never stop.
    pub struct Transmitter {
        fs: f64,
        kind: Sent,
        at: u64,
    }

    enum Sent {
        /// Broadcast TV in AM with a still picture, as a round of cs8.
        Card(Vec<u8>),
        /// A drone's camera in FM: what is over the horizon and under it as rounds of video, the horizon cut between them
        /// as it sways. The phase is in turns of 2^32.
        Drone { sky: Vec<i16>, ground: Vec<i16>, phase: u32, step: f64, offset: f64, seed: u32, table: Vec<[i8; 2]> },
    }

    impl Transmitter {
        /// The test card on a vision carrier `offset_hz` from the centre, a chord for its sound.
        pub fn card(fs: f64, offset_hz: f64) -> Transmitter {
            let n = (fs * ROUND_S).round() as usize;
            // a carrier that comes round with the picture
            let offset_hz = (offset_hz * ROUND_S).round() / ROUND_S;
            let p = Path { offset_hz, drift: 0.0, sigma: 0.012, seed: 21 };
            // the filter's ends are cut off: the round is the middle of a longer piece
            let edge = 400;
            let x = am(fs, (n + 2 * edge) as f64 / fs, System::Pal, 5.5, &card, &p);
            Transmitter { fs, kind: Sent::Card(cs8(&x[edge..edge + n])), at: 0 }
        }

        /// The drone's camera `offset_hz` from the centre, `deviation_hz` from the sync's tip to white, its motors for sound.
        pub fn drone(fs: f64, offset_hz: f64, deviation_hz: f64) -> Transmitter {
            let n = (fs * ROUND_S).round() as usize;
            let round = |scene: Scene| -> Vec<i16> {
                (0..n)
                    .map(|i| {
                        let t = i as f64 / fs;
                        let hum: f64 = [(187.5, 0.5), (375.0, 0.3), (562.5, 0.2)].iter().map(|(hz, a)| a / hz * (TAU * hz * t).cos()).sum();
                        let sound = 0.08 * (TAU * (6.5e6 * t).fract() - 25e3 * hum).cos();
                        ((composite(t, System::Pal, scene) - 0.2 + sound) * 16_384.0) as i16
                    })
                    .collect()
            };
            let table = (0..1024).map(|k| (TAU * k as f64 / 1024.0).sin_cos()).map(|(s, c)| [(c * 56.0) as i8, (s * 56.0) as i8]).collect();
            let turn = 2f64.powi(32) / fs;
            let kind = Sent::Drone {
                sky: round(&sky),
                ground: round(&ground),
                phase: 0,
                step: deviation_hz / 1.4 / 16_384.0 * turn,
                offset: offset_hz * turn,
                seed: 7,
                table,
            };
            Transmitter { fs, kind, at: 0 }
        }

        /// The next `n` samples as cs8.
        pub fn next(&mut self, n: usize) -> Vec<u8> {
            let (fs, from) = (self.fs, self.at);
            self.at += n as u64;
            match &mut self.kind {
                Sent::Card(round) => {
                    let mut at = 2 * (from as usize % (round.len() / 2));
                    let mut out = Vec::with_capacity(2 * n);
                    while out.len() < 2 * n {
                        let k = (round.len() - at).min(2 * n - out.len());
                        out.extend_from_slice(&round[at..at + k]);
                        at = (at + k) % round.len();
                    }
                    out
                }
                Sent::Drone { sky, ground, phase, step, offset, seed, table } => {
                    let mut out = Vec::with_capacity(2 * n);
                    let (line, (h, half)) = (fs / 15_625.0, (T625.rows as f64, 312.5));
                    let mut i = from;
                    let end = from + n as u64;
                    while i < end {
                        // one line at a time: where the horizon crosses it
                        let k = (i as f64 / line + 1e-6).floor();
                        let to = (((k + 1.0) * line).ceil() as u64).min(end).max(i + 1);
                        let t = i as f64 / fs;
                        let row = (k.rem_euclid(half) - 22.0) / h;
                        let (level, slope) = (0.45 + 0.1 * (0.9 * t).sin(), 0.35 * (0.6 * t).sin());
                        let x = 0.5 + (row - level) / if slope.abs() < 1e-3 { 1e-3 } else { slope };
                        let cut = k * line + fs * 1e-6 * (T625.active.0 + x.clamp(-1.0, 2.0) * (T625.active.1 - T625.active.0));
                        let cut = (cut.max(0.0) as u64).clamp(i, to);
                        let (left, right) = if slope > 0.0 { (&*ground, &*sky) } else { (&*sky, &*ground) };
                        for (what, a, b) in [(left, i, cut), (right, cut, to)] {
                            for j in a..b {
                                let v = what[(j % what.len() as u64) as usize] as f64;
                                *phase = phase.wrapping_add((*offset + *step * v) as i64 as u32);
                                *seed ^= *seed << 13;
                                *seed ^= *seed >> 17;
                                *seed ^= *seed << 5;
                                let [c, s] = table[(*phase >> 22) as usize];
                                out.push((c + ((*seed & 7) as i8 - 3)) as u8);
                                out.push((s + ((*seed >> 8 & 7) as i8 - 3)) as u8);
                            }
                        }
                        i = to;
                    }
                    out
                }
            }
        }
    }

    /// As the radio gives it.
    pub fn cs8(x: &[Complex32]) -> Vec<u8> {
        x.iter().flat_map(|v| [(v.re * 127.0) as i8 as u8, (v.im * 127.0) as i8 as u8]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{Path, System, Transmitter, am, bars, cs8, fm};
    use super::*;

    /// Everything a stream of `x` gives, in the blocks a radio sends.
    fn watch(x: &[Complex32], fs: f64, offset: f64, width: f64) -> (Listener, Vec<Picture>, Vec<f32>) {
        let mut l = Listener::new(fs, offset, width);
        let (mut pictures, mut sound) = (Vec::new(), Vec::new());
        for b in cs8(x).chunks(262_144 / 2) {
            l.push(b);
            pictures.extend(l.pictures.drain(..));
            sound.append(&mut l.sound);
        }
        (l, pictures, sound)
    }

    /// The mean colour about a place in the picture.
    fn at(p: &Picture, x: f64, y: f64) -> [f64; 3] {
        let (cx, cy) = ((x * WIDTH as f64) as usize, (y * p.height as f64) as usize);
        let mut s = [0f64; 3];
        for r in cy - 4..cy + 4 {
            for c in cx - 8..cx + 8 {
                for (k, s) in s.iter_mut().enumerate() {
                    *s += p.rgba[(r * WIDTH + c) * 4 + k] as f64 / 255.0 / 128.0;
                }
            }
        }
        s
    }

    /// How far the picture's bars and ramp are from the scene's, at worst.
    fn error(p: &Picture, colour: bool) -> f64 {
        let mut worst = 0f64;
        for (x, y) in (0..8).map(|k| (k as f64 / 8.0 + 1.0 / 16.0, 0.3)).chain((1..8).map(|k| (k as f64 / 8.0, 0.68))) {
            let want = bars(x, y, 0.0);
            let grey = 0.299 * want[0] + 0.587 * want[1] + 0.114 * want[2];
            let got = at(p, x, y);
            for k in 0..3 {
                worst = worst.max((got[k] - if colour { want[k] } else { grey }).abs());
            }
        }
        worst
    }

    /// The share of the sound's power in its 1 kHz tone, and the tone's level.
    fn tone(sound: &[f32], rate: f64) -> (f64, f64) {
        let s = &sound[sound.len() / 3..];
        let mean = s.iter().sum::<f32>() as f64 / s.len() as f64;
        let z: Complex64 = s.iter().enumerate().map(|(i, &v)| Complex64::from_polar(v as f64 - mean, TAU * 1e3 / rate * i as f64)).sum();
        let power = s.iter().map(|&v| (v as f64 - mean).powi(2)).sum::<f64>() / s.len() as f64;
        let a = 2.0 * z.norm() / s.len() as f64;
        (a * a / 2.0 / power, a)
    }

    #[test]
    fn pal_broadcast_in_colour_with_sound() {
        let fs = 1e7;
        let p = Path { offset_hz: -2.75e6 + 1.3e3, drift: 40e-6, sigma: 0.008, seed: 1 };
        let (l, pictures, sound) = watch(&am(fs, 0.5, System::Pal, 5.5, &bars, &p), fs, 0.0, 7e6);
        let s = l.status();
        assert!(s.locked && s.sound && s.colour == Some("PAL") && s.sound_mhz == Some(5.5), "{s:?}");
        let last = pictures.last().expect("pictures");
        assert_eq!(last.height, 576);
        assert!(error(last, true) < 0.08, "{}", error(last, true));
        let (share, level) = tone(&sound, l.sound_rate());
        assert!(share > 0.95 && (level - 0.6).abs() < 0.08, "{share} {level}");
    }

    #[test]
    fn ntsc_broadcast_in_colour_with_sound() {
        let fs = 8e6;
        let p = Path { offset_hz: -1.75e6 - 2.1e3, drift: -30e-6, sigma: 0.008, seed: 2 };
        let (l, pictures, sound) = watch(&am(fs, 0.5, System::Ntsc, 4.5, &bars, &p), fs, 0.0, 6e6);
        let s = l.status();
        assert!(s.locked && s.sound && s.colour == Some("NTSC"), "{s:?}");
        let last = pictures.last().expect("pictures");
        assert_eq!(last.height, 480);
        assert!(error(last, true) < 0.08, "{}", error(last, true));
        let (share, level) = tone(&sound, l.sound_rate());
        assert!(share > 0.95 && (level - 0.6).abs() < 0.08, "{share} {level}");
    }

    #[test]
    fn a_narrow_radio_gives_black_and_white() {
        // an RTL-SDR's 2.56 MS/s: no room for the colour or the sound
        let fs = 2.56e6;
        let p = Path { offset_hz: -0.7e6, drift: 20e-6, sigma: 0.008, seed: 3 };
        let (l, pictures, sound) = watch(&am(fs, 0.5, System::Pal, 5.5, &bars, &p), fs, 0.0, 2.4e6);
        let s = l.status();
        assert!(s.locked && s.colour.is_none() && s.narrow && sound.is_empty(), "{s:?}");
        let last = pictures.last().expect("pictures");
        assert!(error(last, false) < 0.08, "{}", error(last, false));
    }

    #[test]
    fn video_in_fm_with_and_without_emphasis() {
        let fs = 2e7;
        for (system, emphasis, seed) in [(System::Pal, true, 4), (System::Ntsc, false, 5), (System::Mono, true, 6)] {
            let p = Path { offset_hz: 0.4e6, drift: 60e-6, sigma: 0.03, seed };
            let (l, pictures, sound) = watch(&fm(fs, 0.4, system, 6.5, 6e6, emphasis, &bars, &p), fs, 0.0, 16e6);
            let s = l.status();
            let colour = match system {
                System::Pal => Some("PAL"),
                System::Ntsc => Some("NTSC"),
                System::Mono => None,
            };
            assert!(s.locked && s.sound && s.colour == colour, "{system:?} {s:?}");
            let last = pictures.last().expect("pictures");
            assert!(error(last, colour.is_some()) < 0.12, "{system:?}: {}", error(last, colour.is_some()));
            let (share, level) = tone(&sound, l.sound_rate());
            assert!(share > 0.9, "{system:?} {share} {level}");
        }
    }

    #[test]
    fn noise_does_not_break_the_lines() {
        // white 14 dB over the noise in the video: snow, but a picture that stands still
        let fs = 1e7;
        let p = Path { offset_hz: -2.75e6, drift: -50e-6, sigma: 0.05, seed: 7 };
        let (l, pictures, _) = watch(&am(fs, 0.5, System::Pal, 5.5, &bars, &p), fs, 0.0, 7e6);
        let s = l.status();
        assert!(s.locked && pictures.len() > 14, "{s:?} {}", pictures.len());
        let worst = pictures[4..].iter().map(|p| error(p, true)).fold(0.0, f64::max);
        assert!(worst < 0.3, "{worst} {:?}", pictures.iter().map(|p| (error(p, true) * 100.0) as i32).collect::<Vec<_>>());
    }

    #[test]
    fn the_lines_stay_in_step_over_a_gap() {
        let fs = 1e7;
        let p = Path { offset_hz: -2.75e6, drift: 40e-6, sigma: 0.008, seed: 8 };
        let x = cs8(&am(fs, 0.6, System::Pal, 5.5, &bars, &p));
        let mut l = Listener::new(fs, 0.0, 7e6);
        l.push(&x[..2 * 3_000_000]);
        l.skip(400_000);
        l.pictures.clear();
        l.push(&x[2 * 3_400_000..2 * 4_600_000]);
        assert!(l.status().locked);
        assert!(l.pictures.len() >= 3, "{}", l.pictures.len());
        assert!(error(l.pictures.back().unwrap(), true) < 0.1, "{}", error(l.pictures.back().unwrap(), true));
    }

    #[test]
    fn the_demo_sends_both() {
        for (mut tx, fs, name) in [(Transmitter::card(1e7, -2.75e6), 1e7, "am"), (Transmitter::drone(2e7, 0.0, 6e6), 2e7, "fm")] {
            let mut l = Listener::new(fs, 0.0, if name == "am" { 7e6 } else { 16e6 });
            // more than two rounds, so that their seams are heard too
            for _ in 0..(0.45 * fs / 65_536.0) as usize {
                l.push(&tx.next(65_536));
            }
            let s = l.status();
            assert!(s.locked && s.colour == Some("PAL") && s.sound && s.video.as_ref().is_some_and(|v| v.modulation == name), "{s:?}");
            assert!(s.pictures >= 14, "{s:?}");
            // the sound and the picture go by the same clock
            assert!((l.sound_at_s() + l.sound.len() as f64 / l.sound_rate() - 0.45).abs() < 0.02, "{}", l.sound_at_s());
            assert!((l.pictures.back().unwrap().at_s - 0.42).abs() < 0.03, "{}", l.pictures.back().unwrap().at_s);
        }
    }

    #[test]
    fn a_gap_of_any_length_is_got_over() {
        for (camera, fs, width) in [(false, 1e7, 7e6), (true, 2e7, 16e6)] {
            let mut tx = if camera { Transmitter::drone(fs, 0.0, 6e6) } else { Transmitter::card(fs, -2.75e6) };
            let mut l = Listener::new(fs, 0.0, width);
            let mut push = |l: &mut Listener, s: f64| (0..(s * fs / 131_072.0).ceil() as usize).for_each(|_| l.push(&tx.next(131_072)));
            push(&mut l, 0.15);
            for gap in [0.0131, 0.3, 0.0067, 0.61, 1.7, 0.09, 12.3] {
                l.skip((gap * fs) as u64);
                l.pictures.clear();
                l.sound.clear();
                push(&mut l, 0.25);
                let s = l.status();
                assert!(s.locked && s.sound && !l.pictures.is_empty(), "{gap} s, camera {camera}: {s:?}");
                let at = l.pictures.back().unwrap().at_s;
                assert!((at - s.seconds).abs() < 0.06 && (l.sound_at_s() + l.sound.len() as f64 / l.sound_rate() - s.seconds).abs() < 0.02, "{gap}: {at} {}", s.seconds);
            }
        }
    }

    #[test]
    fn noise_has_no_picture() {
        let mut noise = crate::video::synth::Noise(9);
        let x: Vec<Complex32> = (0..5_000_000).map(|_| Complex32::new(noise.gauss(), noise.gauss()) * 0.2).collect();
        let (l, pictures, sound) = watch(&x, 1e7, 0.0, 7e6);
        assert!(l.status().video.is_none() && pictures.is_empty() && sound.is_empty());
    }
}
