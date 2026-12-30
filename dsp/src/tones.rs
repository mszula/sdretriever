//! Two tones that take turns, 100 a second and 170 Hz apart: how NAVTEX and the calls of ships (DSC) are sent on medium and
//! short waves (F1B). A channel of a stream is brought down, and the strength of tones 17 Hz apart is measured over a bit, for
//! a radio that is some way off.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use rustfft::num_complex::{Complex32, Complex64};

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;

pub(crate) const BAUD: f64 = 100.0;
/// From the middle to either tone.
pub(crate) const SHIFT_HZ: f64 = 85.0;
/// Between the tones that are measured: a tenth of the way from the lower to the higher.
pub(crate) const STEP_HZ: f64 = 2.0 * SHIFT_HZ / STEPS as f64;
pub(crate) const STEPS: usize = 10;

/// What a channel is brought down to, about, Hz.
const RATE: f64 = 1600.0;
const MIDDLE_RATE: f64 = 32_000.0;

/// This many times the usual power is a crackle.
const CRACKLE: f32 = 12.0;

/// How far off a channel a station is looked for: a station keeps to 10 Hz, a radio's clock to 30 millionths. No further
/// than halfway to the next channel.
fn reach_hz(hz: f64) -> f64 {
    (20.0 + 30e-6 * hz).min(240.0)
}

/// The strength of a tone over the last bit, sample by sample.
struct Tone {
    turn: Complex64,
    at: Complex64,
    /// The bit's samples, turned.
    bit: VecDeque<Complex64>,
    sum: Complex64,
    strength: Vec<f32>,
}

impl Tone {
    fn new(hz: f64, rate: f64, len: usize) -> Self {
        let bit = VecDeque::from(vec![Complex64::default(); len]);
        Self { turn: Complex64::from_polar(1.0, -TAU * hz / rate), at: Complex64::new(1.0, 0.0), bit, sum: Complex64::default(), strength: Vec::new() }
    }

    fn push(&mut self, z: &[Complex32]) {
        for v in z {
            let x = Complex64::new(v.re as f64, v.im as f64) * self.at;
            self.at *= self.turn;
            self.sum += x - self.bit.pop_front().unwrap_or_default();
            self.bit.push_back(x);
            self.strength.push(self.sum.norm() as f32);
        }
        self.at /= self.at.norm();
        self.sum = self.bit.iter().sum();
    }
}

/// The tones around one channel, for its last seconds. Places in time are samples of all since the beginning.
pub(crate) struct Tones {
    /// Samples of the stream taken at a time.
    pub piece: usize,
    pub rate: f64,
    /// Samples in a bit.
    pub bit: f64,
    /// How much later the strength comes than what it is of.
    pub late_s: f64,
    mixer: Mixer,
    first: ComplexDecimator,
    second: ComplexDecimator,
    middle: Vec<Complex32>,
    /// The usual power there, and how fast it is learnt.
    usual: f32,
    learns: f32,
    tones: Vec<Tone>,
    /// Samples dropped from the front of the tones' strength.
    gone: u64,
}

impl Tones {
    pub fn new(fs: f64, center_hz: f64, hz: f64) -> Self {
        let a = ((fs / MIDDLE_RATE).round() as usize).max(1);
        let fs1 = fs / a as f64;
        let b = ((fs1 / RATE).round() as usize).max(1);
        let rate = fs1 / b as f64;
        // broadcasters of medium waves are next door: nothing of them may fold into the channel
        let first = lowpass(8 * a, 0.5 * fs1, fs);
        let reach = reach_hz(hz);
        let second = lowpass((3.3 * fs1 / 150.0) as usize, reach + SHIFT_HZ + 120.0, fs1);
        let late_s = (first.len() - 1) as f64 / 2.0 / fs + (second.len() - 1) as f64 / 2.0 / fs1;
        let bit = rate / BAUD;
        let side = (reach / STEP_HZ).ceil() as i32;
        let half = STEPS as i32 / 2;
        let tones = (-side - half..=side + half).map(|k| Tone::new(k as f64 * STEP_HZ, rate, bit.round() as usize)).collect();
        Self {
            piece: ((fs / 4.0) as usize).max(1),
            rate,
            bit,
            late_s,
            mixer: Mixer::new(hz - center_hz, fs),
            first: ComplexDecimator::new(first, a),
            second: ComplexDecimator::new(second, b),
            middle: Vec::new(),
            usual: 0.0,
            learns: (1.0 / (0.05 * fs1)) as f32,
            tones,
            gone: 0,
        }
    }

    /// The next part of the stream, `piece` samples at most.
    pub fn push(&mut self, part: &[Complex32]) {
        let mut x = part.to_vec();
        self.mixer.process(&mut x);
        self.middle.clear();
        self.first.process(&x, &mut self.middle);
        self.soften();
        let mut z = Vec::new();
        self.second.process(&self.middle, &mut z);
        for t in &mut self.tones {
            t.push(&z);
        }
    }

    /// Forgets all but the last seconds.
    pub fn keep(&mut self, seconds: f64) {
        let extra = self.kept().saturating_sub((seconds * self.rate) as usize);
        for t in &mut self.tones {
            t.strength.drain(..extra);
        }
        self.gone += extra as u64;
    }

    /// Crackles are short here and strong. Past the next filter they would be as long as bits, so they are taken down to
    /// the usual power before it.
    fn soften(&mut self) {
        for v in &mut self.middle {
            let p = v.norm_sqr();
            if self.usual == 0.0 {
                self.usual = p;
            }
            if p > CRACKLE * self.usual {
                *v *= (self.usual / p).sqrt();
            }
            self.usual += self.learns * (p.min(CRACKLE * self.usual) - self.usual);
        }
    }

    /// Samples that are kept.
    pub fn kept(&self) -> usize {
        self.tones[0].strength.len()
    }

    /// Samples so far.
    pub fn now(&self) -> u64 {
        self.gone + self.kept() as u64
    }

    /// How many places there are for the lower tone; the higher one is `STEPS` further.
    pub fn places(&self) -> usize {
        self.tones.len() - STEPS
    }

    /// How far off the channel a station with its lower tone in a place is, with the radio's own error.
    pub fn off_hz(&self, tone: usize) -> f64 {
        let middle = (self.tones.len() - 1) as f64 / 2.0;
        ((tone + STEPS / 2) as f64 - middle) * STEP_HZ
    }

    /// The strength of tone `k` over the bit that ends at sample `at` of all.
    fn strength(&self, k: usize, at: f64) -> f32 {
        let i = at - self.gone as f64;
        let s = &self.tones[k].strength;
        if i < 0.0 || i as usize + 1 >= s.len() {
            return 0.0;
        }
        let f = i.fract() as f32;
        s[i as usize] * (1.0 - f) + s[i as usize + 1] * f
    }

    /// How much more of the higher tone than of the lower there is in the bit that ends at `at`, and how much of both.
    pub fn pair(&self, tone: usize, at: f64) -> (f32, f32) {
        let (low, high) = (self.strength(tone, at), self.strength(tone + STEPS, at));
        (high - low, high + low)
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A station on the air.
pub(crate) struct Station {
    pub hz: f64,
    /// When it begins, s.
    pub at_s: f64,
    /// 1 for the higher tone.
    pub bits: Vec<u8>,
    pub power: f32,
}

/// What is between the stations and the samples.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Path {
    /// As `voice::Air::noise`.
    pub noise: f32,
    /// How far off the receiver is tuned.
    pub off_hz: f64,
    /// How much faster than the receiver's the stations' clocks are.
    pub drift_ppm: f64,
    /// Seconds from one fade to nothing to the next, 0 for none.
    pub fades_s: f64,
    /// Crackles a second, each a few milliseconds of noise a hundred times as strong.
    pub crackles: f64,
}

/// The stations as a receiver at `fs` hears them around `center_hz`, for `seconds` from `start_s` on.
pub(crate) fn synth(stations: &[Station], start_s: f64, seconds: f64, fs: f64, center_hz: f64, path: Path, seed: u64) -> Vec<Complex32> {
    let mut g = crate::voice::Lcg(seed);
    let n = (seconds * fs) as usize;
    let crackle = (0.004 * fs) as usize;
    let mut loud = 0usize;
    let mut out: Vec<Complex32> = (0..n)
        .map(|_| {
            if path.crackles > 0.0 && ((g.next() + 0.5) as f64) < path.crackles / fs {
                loud = crackle;
            }
            loud = loud.saturating_sub(1);
            let a = if loud > 0 { 100.0 * path.noise } else { path.noise };
            Complex32::new(a * g.next(), a * g.next())
        })
        .collect();
    for s in stations {
        let mut phase = 0f64;
        for (i, o) in out.iter_mut().enumerate() {
            let t = start_s + i as f64 / fs;
            let bit = (t - s.at_s) * BAUD * (1.0 + path.drift_ppm * 1e-6);
            if bit < 0.0 || bit as usize >= s.bits.len() {
                continue;
            }
            let tone = if s.bits[bit as usize] == 1 { SHIFT_HZ } else { -SHIFT_HZ };
            phase = (phase + TAU * (s.hz - center_hz + path.off_hz + tone) / fs) % TAU;
            let fade = if path.fades_s > 0.0 { (TAU / 2.0 * t / path.fades_s).sin().abs() as f32 } else { 1.0 };
            *o += Complex32::from_polar(s.power * fade, phase as f32);
        }
    }
    out
}
