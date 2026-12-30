//! The whole airband at once: every channel of 118–137 MHz out of one wide stream, and in the speaker whichever one
//! somebody speaks on. (Listening to one channel goes through receiver.rs.)
//!
//! One transform of 0.8 ms, most of it new each time, serves everything. Its power, averaged over 20 ms, shows the
//! carriers: a line well over the noise beside it that holds most of the power around it, which AM does however loud it
//! gets and data does not. A channel is cut out of the same transform (overlap-save): 32 of its bins back to time are
//! 39 kS/s around the carrier, so another open channel costs next to nothing and each has its own receiver from its first
//! moment. The sound comes a quarter of a second late. That is long enough to hear what is no voice (ACARS), and to take
//! back the noise after a carrier that has just gone.
//!
//! A carrier that never stops (ATIS, VOLMET, the radio's own lines) would keep the speaker for itself, so after a while
//! it is left alone, and so is what was already on at the start, until it stops for the first time.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::{ComplexDecimator, RealDecimator, lowpass};

/// 16384 of them at 20 MS/s: a power of two is twice as fast as a rounder number.
const BIN_HZ: f64 = 20e6 / 16384.0;
/// Bins of a channel, and so the rate it comes at: 39 kS/s.
const K: usize = 32;
const IF_RATE: f64 = K as f64 * BIN_HZ;
pub const AUDIO_RATE: f64 = IF_RATE / 2.0;
/// Channels stand 8.33 kHz apart, a third of the older 25 kHz.
const STEP_HZ: f64 = 25_000.0 / 3.0;

/// Samples of a channel that a transform brings, the rest of the `K` being the filter's run-in: 1560 transforms a second.
const NEW: usize = 25;
/// Transforms in a look at the band (20 ms); every other one counts for it.
const LOOK: usize = 32;
const LOOKS_PER_S: f64 = IF_RATE / (NEW * LOOK) as f64;
/// Sound of one look.
const LOOK_AUDIO: usize = NEW * LOOK / 2;
/// A carrier begins this many times over the noise of its bin, and is there while over the second.
const OPEN: f32 = 10.0;
const STAY: f32 = 4.0;
/// One this many times weaker (25 dB) than another is its ghost if it is on the other side of the radio's centre, where the
/// two halves of the signal don't quite cancel, or if it began together with it or while the
/// samples were clipped.
const GHOST: f32 = 300.0;
/// Looks it has to be there for, and looks without it that end it.
const APPEARS: u32 = 2;
const GONE: u32 = 3;
/// Audio looked at in one piece, and by which the sound is late: 0.25 s.
const PIECE: usize = 5000;
/// Looks to wait for the answer on a channel before another one gets the speaker.
const ANSWER: u64 = 2 * LOOKS_PER_S as u64;
/// What is on in the first looks was on before.
const START: u64 = LOOKS_PER_S as u64 / 2;
/// Looks after which a carrier is one that never stops, and how long it has to be off to be another one.
const STEADY: u64 = 45 * LOOKS_PER_S as u64;
const RESTED: u64 = 5 * LOOKS_PER_S as u64;
/// Pieces of a steady carrier listened to, for whether there is a voice on it at all.
const STEADY_PIECES: u32 = 20;

/// Speech on a channel, once it is over (or for one that never stops, once).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Heard {
    pub hz: f64,
    pub seconds: f32,
    /// The carrier over the noise in its bin.
    pub db: f32,
    /// It does not stop: ATIS, VOLMET.
    pub steady: bool,
}

pub struct Airband {
    /// Samples of a transform.
    n: usize,
    centre_hz: f64,
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    /// Of them new each time.
    hop: usize,
    /// The samples of the next transform, there up to `filled`.
    block: Vec<Complex32>,
    filled: usize,
    /// Samples at the end of their scale since the last look.
    clipped: usize,
    /// The transform, from the lowest frequency up.
    spectrum: Vec<Complex32>,
    work: Vec<Complex32>,
    scratch: Vec<Complex32>,
    transforms: u64,
    /// Power of the band's bins in this look; the first of them is `first` bins from the centre.
    psd: Vec<f32>,
    first: i64,
    looks: u64,
    /// The channel filter over the bins of a channel.
    shape: [Complex32; K],
    carriers: Vec<Carrier>,
    /// Channels whose carrier does not stop: when it was last there.
    steady: HashMap<i64, u64>,
    skipped: HashSet<i64>,
    /// The channel in the speaker, also for a while after it falls silent.
    playing: Option<i64>,
    silent_since: u64,
    heard: Vec<Heard>,
}

struct Carrier {
    /// From the centre.
    bin: i64,
    channel: i64,
    since: u64,
    seen: u32,
    missed: u32,
    peak: f32,
    steady: bool,
    /// On since before the start: left alone until it stops.
    early: bool,
    told: bool,
    /// It is over, and only the last of its sound is still to be played.
    ended: bool,
    pieces: u32,
    /// Pieces with speech in them, and with data.
    speech: u32,
    data: u32,
    rx: Option<Rx>,
}

impl Carrier {
    /// More than one hiss of a voice makes data.
    fn is_data(&self) -> bool {
        self.data > self.speech
    }
}

/// One channel's receiver.
struct Rx {
    filter: ComplexDecimator,
    to_audio: RealDecimator,
    level: f32,
    settling: usize,
    /// The last quarter of a second of sound, and what is older than that.
    held: VecDeque<f32>,
    ready: VecDeque<f32>,
    piece: Vec<f32>,
    z: Vec<Complex32>,
    audio: Vec<f32>,
}

impl Rx {
    fn new() -> Self {
        Self {
            filter: ComplexDecimator::new(lowpass(129, 3.8e3, IF_RATE), 1),
            to_audio: RealDecimator::new(lowpass(41, 4.5e3, IF_RATE), 2),
            level: 0.0,
            // the filter's own length, then as long for the first level
            settling: 256,
            held: VecDeque::new(),
            ready: VecDeque::new(),
            piece: Vec::new(),
            z: Vec::new(),
            audio: Vec::new(),
        }
    }

    fn push(&mut self, x: &[Complex32]) {
        self.z.clear();
        self.filter.process(x, &mut self.z);
        self.audio.clear();
        let slow = 1.0 - (-1.0 / (0.02 * IF_RATE as f32)).exp();
        for v in &self.z {
            let e = v.norm();
            if self.settling > 0 {
                self.settling -= 1;
                if self.settling < 128 {
                    self.level += e / 128.0;
                }
                self.audio.push(0.0);
                continue;
            }
            self.level += slow * (e - self.level);
            // over the carrier: as loud from near as from far
            self.audio.push(((e - self.level) / self.level.max(1e-9)).clamp(-1.5, 1.5));
        }
        let mut out = Vec::with_capacity(self.audio.len() / 2 + 1);
        self.to_audio.process(&self.audio, &mut out);
        self.piece.extend_from_slice(&out);
        self.held.extend(out);
        while self.held.len() > PIECE {
            self.ready.push_back(self.held.pop_front().unwrap());
        }
    }
}

/// What a piece of sound is.
#[derive(Debug, PartialEq)]
enum Piece {
    Speech,
    Data,
    /// A bare carrier, noise, a pause.
    Nothing,
}

/// Speech has most of its power low down; the two tones of ACARS (1200 and 2400 Hz, 2400 bit/s) fill what lies between
/// them and little else; noise is alike everywhere.
fn tell(audio: &[f32], fft: &dyn Fft<f32>) -> Piece {
    let n = fft.len();
    let mut buf: Vec<Complex32> = audio.iter().take(n).map(|&v| Complex32::new(v, 0.0)).collect();
    let rms = (buf.iter().map(|v| v.re * v.re).sum::<f32>() / buf.len() as f32).sqrt();
    if rms < 0.03 {
        return Piece::Nothing;
    }
    buf.resize(n, Complex32::default());
    fft.process(&mut buf);
    let bin = |hz: f64| (hz / AUDIO_RATE * n as f64) as usize;
    let density = |lo: f64, hi: f64| buf[bin(lo)..bin(hi)].iter().map(|v| v.norm_sqr()).sum::<f32>() / (hi - lo) as f32;
    let (low, tones, high) = (density(200.0, 1000.0), density(1000.0, 2600.0), density(2900.0, 3700.0));
    if tones > 1.8 * low {
        return if rms > 0.15 { Piece::Data } else { Piece::Nothing };
    }
    if low > 1.8 * high { Piece::Speech } else { Piece::Nothing }
}

impl Airband {
    /// `centre_hz`: where the radio is tuned; the band from `lo_hz` to `hi_hz` is watched. `fs`: 20 MS/s, or a half, a quarter
    /// and so on of it.
    pub fn new(fs: f64, centre_hz: f64, lo_hz: f64, hi_hz: f64) -> Self {
        let n = (fs / BIN_HZ).round() as usize;
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(n);
        let ifft = planner.plan_fft_inverse(K);
        // half a channel's bins of room
        let edge = n as i64 / 2 - K as i64 / 2;
        let at = |hz: f64| (((hz - centre_hz) / BIN_HZ).round() as i64).clamp(-edge, edge);
        let (first, last) = (at(lo_hz - STEP_HZ / 2.0), at(hi_hz + STEP_HZ / 2.0));
        let hop = n / K * NEW;
        // as long as the run-in: flat over the channel, and nothing left where 39 kS/s would fold onto it
        let h = lowpass(n - hop - 1, 12e3, fs);
        let mut shape = [Complex32::default(); K];
        for (j, s) in shape.iter_mut().enumerate() {
            let b = if j < K / 2 { j as f64 } else { j as f64 - K as f64 };
            let w = -2.0 * std::f64::consts::PI * b / n as f64;
            let (re, im) = h.iter().enumerate().fold((0f64, 0f64), |(re, im), (i, &c)| (re + c as f64 * (w * i as f64).cos(), im + c as f64 * (w * i as f64).sin()));
            *s = Complex32::new(re as f32, im as f32) / n as f32;
        }
        Self {
            n,
            hop,
            centre_hz,
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            ifft,
            block: vec![Complex32::default(); n],
            filled: n - hop,
            clipped: 0,
            spectrum: vec![Complex32::default(); n],
            work: vec![Complex32::default(); n],
            transforms: 0,
            psd: vec![0.0; (last - first + 1).max(0) as usize],
            first,
            looks: 0,
            shape,
            carriers: Vec::new(),
            steady: HashMap::new(),
            skipped: HashSet::new(),
            playing: None,
            silent_since: 0,
            heard: Vec::new(),
        }
    }

    /// Channels the user does not want in the speaker.
    pub fn skip(&mut self, hz: &[f64]) {
        self.skipped = hz.iter().map(|&f| channel_of(f)).collect();
        if self.playing.is_some_and(|c| self.skipped.contains(&c)) {
            self.playing = None;
        }
    }

    /// The channel in the speaker, Hz.
    pub fn playing(&self) -> Option<f64> {
        self.playing.map(channel_hz)
    }

    fn sounding(&self) -> Option<&Carrier> {
        self.carriers.iter().find(|c| Some(c.channel) == self.playing && !c.ended)
    }

    /// Whether its carrier is there.
    pub fn is_open(&self) -> bool {
        self.sounding().is_some()
    }

    /// The level of its carrier, dB full scale.
    pub fn power_db(&self) -> Option<f32> {
        self.sounding()?.rx.as_ref().map(|r| 20.0 * r.level.max(1e-6).log10())
    }

    /// What was said since the last call, channel by channel, played or not.
    pub fn take_heard(&mut self) -> Vec<Heard> {
        std::mem::take(&mut self.heard)
    }

    /// cs8 samples in, sound at AUDIO_RATE out, silence where nobody speaks.
    pub fn push(&mut self, cs8: &[u8]) -> Vec<f32> {
        let mut out = Vec::new();
        let mut rest = cs8;
        while rest.len() >= 2 {
            let take = (rest.len() / 2).min(self.n - self.filled);
            for (v, p) in self.block[self.filled..self.filled + take].iter_mut().zip(rest.chunks_exact(2)) {
                *v = Complex32::new(p[0] as i8 as f32 / 128.0, p[1] as i8 as f32 / 128.0);
                self.clipped += ((p[0] as i8).unsigned_abs().max((p[1] as i8).unsigned_abs()) >= 127) as usize;
            }
            self.filled += take;
            rest = &rest[2 * take..];
            if self.filled == self.n {
                self.transform(&mut out);
                self.block.copy_within(self.hop.., 0);
                self.filled = self.n - self.hop;
            }
        }
        out
    }

    fn transform(&mut self, out: &mut Vec<f32>) {
        let looks = self.transforms % 2 == 0;
        // while no channel is open only the look needs it
        if looks || self.carriers.iter().any(|c| c.rx.is_some()) {
            let half = self.n / 2;
            self.work.copy_from_slice(&self.block);
            self.fft.process_with_scratch(&mut self.work, &mut self.scratch);
            self.spectrum[..half].copy_from_slice(&self.work[half..]);
            self.spectrum[half..].copy_from_slice(&self.work[..half]);
            self.cut_out();
            if looks {
                let from = (half as i64 + self.first) as usize;
                let s = &self.spectrum[from - 1..from + self.psd.len() + 1];
                // Hann's window, in frequency
                for (p, w) in self.psd.iter_mut().zip(s.windows(3)) {
                    *p += (w[1] - (w[0] + w[2]) * 0.5).norm_sqr();
                }
            }
        }
        self.transforms += 1;
        if self.transforms % LOOK as u64 == 0 {
            self.look();
            self.speak(out);
            self.psd.fill(0.0);
            self.looks += 1;
        }
    }

    /// The new samples of every open channel.
    fn cut_out(&mut self) {
        let half = self.n / 2;
        let mut y = [Complex32::default(); K];
        for c in &mut self.carriers {
            let Some(rx) = c.rx.as_mut().filter(|_| !c.ended) else { continue };
            let at = (half as i64 + c.bin) as usize;
            for (j, v) in y.iter_mut().enumerate() {
                let k = if j < K / 2 { at + j } else { at + j - K };
                *v = self.spectrum[k] * self.shape[j];
            }
            self.ifft.process(&mut y);
            // how far the bin has turned since the first transform
            let turn = (c.bin * NEW as i64 * self.transforms as i64).rem_euclid(K as i64);
            let back = Complex32::from_polar(1.0, -2.0 * std::f32::consts::PI * turn as f32 / K as f32);
            y.iter_mut().for_each(|v| *v *= back);
            // the filter's run-in
            rx.push(&y[K - NEW..]);
        }
    }

    /// The noise in a bin, for each stretch of 64 bins: the middle one of its bins, and of the stretches beside it.
    fn noise(&self) -> Vec<f32> {
        let middle = |v: &mut Vec<f32>| {
            let m = v.len() / 2;
            *v.select_nth_unstable_by(m, f32::total_cmp).1
        };
        let each: Vec<f32> = self.psd.chunks(64).map(|c| middle(&mut c.to_vec())).collect();
        (0..each.len()).map(|i| middle(&mut each[i.saturating_sub(2)..(i + 3).min(each.len())].to_vec()).max(1e-30)).collect()
    }

    /// The carriers there are in this look.
    fn look(&mut self) {
        let noise = self.noise();
        let (psd, first, now) = (&self.psd, self.first, self.looks);
        let len = psd.len() as i64;
        let around = |k: i64, by: i64| ((k - by).max(0) as usize)..((k + by + 1).min(len) as usize);

        for c in self.carriers.iter_mut().filter(|c| !c.ended) {
            let k = c.bin - first;
            let top = psd[around(k, 2)].iter().cloned().fold(0.0, f32::max) / noise[k as usize / 64];
            c.peak = c.peak.max(top);
            if top > STAY {
                c.missed = 0;
                c.seen += 1;
            } else {
                c.missed += 1;
            }
        }
        // what never got as far as a channel of its own
        self.carriers.retain(|c| c.rx.is_some() || c.missed == 0 || c.steady || c.seen >= APPEARS);

        for k in 5..len - 5 {
            let floor = noise[k as usize / 64];
            let p = psd[k as usize];
            // the radio's own DC in the middle
            if p <= OPEN * floor || (k + first).abs() <= 2 || psd[around(k, 3)].iter().any(|&v| v > p) {
                continue;
            }
            // the skirts of a strong one beside it
            if psd[around(k, 20)].iter().any(|&v| v > 3000.0 * p) {
                continue;
            }
            // most of the power in the line: with AM at its deepest two thirds of it are the carrier's
            let over = |by: i64| psd[around(k, by)].iter().map(|v| (v - floor).max(0.0)).sum::<f32>();
            if over(1) < 0.6 * over(5) {
                continue;
            }
            // several transmitters of one channel stand a few kHz apart, so that their carriers don't beat
            if self.carriers.iter().any(|c| !c.ended && (c.bin - first - k).abs() <= 8) {
                continue;
            }
            let bin = k + first;
            let mirror = -bin - first;
            if (1..len - 1).contains(&mirror) && psd[around(mirror, 1)].iter().any(|&v| v > GHOST * p) {
                continue;
            }
            let channel = channel_of(self.centre_hz + bin as f64 * BIN_HZ);
            let steady = self.steady.get(&channel).is_some_and(|&last| now - last < RESTED);
            self.carriers.push(Carrier { bin, channel, since: now, seen: 1, missed: 0, peak: p / floor, steady, early: now < START, told: steady, ended: false, pieces: 0, speech: 0, data: 0, rx: None });
        }
        let clipping = std::mem::take(&mut self.clipped) > self.hop * LOOK / 1000;
        let strong: Vec<(u64, f32)> = self.carriers.iter().filter(|c| !c.ended).map(|c| (c.since, c.peak)).collect();
        for c in &mut self.carriers {
            if c.rx.is_none() && c.seen == APPEARS && !c.told {
                if strong.iter().any(|&(since, peak)| (clipping || since.abs_diff(c.since) <= 1) && peak > GHOST * c.peak) {
                    c.told = true;
                } else {
                    c.rx = Some(Rx::new());
                }
            }
        }
    }

    /// Tells voices from data, gives the speaker to one of them, and lets go of the carriers that ended.
    fn speak(&mut self, out: &mut Vec<f32>) {
        let now = self.looks;
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(PIECE);
        for c in &mut self.carriers {
            if c.steady || now - c.since > STEADY {
                c.steady = true;
                self.steady.insert(c.channel, now);
            }
            let Some(rx) = &mut c.rx else { continue };
            // where the carrier has just gone there is noise, which can pass for anything
            while c.missed == 0 && rx.piece.len() >= PIECE {
                let rest = rx.piece.split_off(PIECE);
                let what = tell(&rx.piece, fft.as_ref());
                rx.piece = rest;
                c.pieces += 1;
                c.speech += (what == Piece::Speech) as u32;
                c.data += (what == Piece::Data) as u32;
            }
            if c.steady && c.pieces >= STEADY_PIECES && !c.told {
                c.told = true;
                c.rx = None;
                if 3 * c.speech >= c.pieces && !c.is_data() {
                    self.heard.push(Heard { hz: channel_hz(c.channel), seconds: (now - c.since) as f32 / LOOKS_PER_S as f32, db: 10.0 * c.peak.log10(), steady: true });
                }
            }
        }

        // the ends: the sound since the carrier was last there is noise
        for c in self.carriers.iter_mut().filter(|c| c.missed >= GONE && !c.ended) {
            c.ended = true;
            if let Some(rx) = &mut c.rx {
                let noise = (GONE as usize + 1) * LOOK_AUDIO;
                let good = rx.held.len().saturating_sub(noise);
                // it was too short to tell what it is
                if c.pieces > 0 {
                    rx.ready.extend(rx.held.drain(..good));
                }
                rx.held.clear();
                rx.piece.clear();
            }
            if c.speech > 0 && !c.is_data() && !c.told {
                self.heard.push(Heard { hz: channel_hz(c.channel), seconds: (now - c.since) as f32 / LOOKS_PER_S as f32, db: 10.0 * c.peak.log10(), steady: false });
                c.told = true;
            }
        }

        let skipped = &self.skipped;
        let speaks = |c: &Carrier| c.rx.is_some() && c.pieces > 0 && !c.is_data() && !c.steady && !c.early && !skipped.contains(&c.channel);
        match self.playing.map(|p| self.carriers.iter().any(|c| c.channel == p && speaks(c))) {
            Some(true) => self.silent_since = now,
            Some(false) if now - self.silent_since <= ANSWER => {}
            _ => {
                let next = self.carriers.iter().filter(|c| speaks(c) && !c.ended).max_by(|a, b| a.peak.total_cmp(&b.peak));
                self.playing = next.map(|c| c.channel);
                self.silent_since = now;
            }
        }
        let from = out.len();
        out.resize(from + LOOK_AUDIO, 0.0);
        let mut sounds = false;
        for c in &mut self.carriers {
            let Some(rx) = &mut c.rx else { continue };
            if self.playing != Some(c.channel) {
                rx.ready.clear();
            } else if !sounds {
                // an answer on the channel waits for the end of the call
                sounds = true;
                for v in &mut out[from..] {
                    let Some(s) = rx.ready.pop_front() else { break };
                    *v = (0.7 * s).clamp(-1.0, 1.0);
                }
            }
        }
        self.carriers.retain(|c| !c.ended || c.rx.as_ref().is_some_and(|r| !r.ready.is_empty()));
    }
}

/// Channels count from 0 Hz.
fn channel_of(hz: f64) -> i64 {
    (hz / STEP_HZ).round() as i64
}

fn channel_hz(channel: i64) -> f64 {
    (channel as f64 * STEP_HZ).round()
}

// ---------------------------------------------------------------- synthesis (tests and the demo)

pub mod synth {
    use rustfft::num_complex::Complex32;

    /// One transmitter: from the centre, when it is on (from, to, in a cycle of `cycle_s`), what is on its carrier.
    pub struct Station {
        pub offset_hz: f64,
        pub on: Vec<(f64, f64)>,
        pub cycle_s: f64,
        pub audio: Vec<f32>,
        /// Amplitude of the carrier, full scale 1.
        pub level: f32,
        pub depth: f32,
    }

    /// Audio is at this rate.
    pub const RATE: f64 = 24_000.0;

    /// A stream of several stations over noise.
    pub struct Band {
        fs: f64,
        pub stations: Vec<Station>,
        phases: Vec<Complex32>,
        at: u64,
        noise: f32,
        rng: u64,
    }

    impl Band {
        /// `noise`: RMS of I and of Q, full scale 1.
        pub fn new(fs: f64, stations: Vec<Station>, noise: f32, seed: u64) -> Self {
            Self { fs, phases: vec![Complex32::new(1.0, 0.0); stations.len()], stations, at: 0, noise, rng: seed | 1 }
        }

        fn uniform(&mut self) -> f32 {
            self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.rng >> 40) as f32 / (1u64 << 24) as f32
        }

        /// The next `n` samples, cs8.
        pub fn next(&mut self, n: usize) -> Vec<u8> {
            let mut x = vec![Complex32::default(); n];
            for (s, ph) in self.stations.iter().zip(&mut self.phases) {
                let step = Complex32::from_polar(1.0, (2.0 * std::f64::consts::PI * s.offset_hz / self.fs) as f32);
                for (i, v) in x.iter_mut().enumerate() {
                    let t = (self.at + i as u64) as f64 / self.fs;
                    let c = t % s.cycle_s;
                    if s.on.iter().any(|&(a, b)| c >= a && c < b) {
                        let pos = t * RATE;
                        let (k, f) = (pos as usize, pos.fract() as f32);
                        let m = s.audio[k % s.audio.len()] * (1.0 - f) + s.audio[(k + 1) % s.audio.len()] * f;
                        *v += *ph * (s.level * (1.0 + s.depth * m));
                    }
                    *ph *= step;
                }
                *ph /= ph.norm();
            }
            self.at += n as u64;
            let mut out = Vec::with_capacity(2 * n);
            for v in x {
                // a sum of three is near enough to a bell curve here
                let mut g = || (self.uniform() + self.uniform() + self.uniform() - 1.5) * 2.0 * self.noise;
                let w = v + Complex32::new(g(), g());
                out.push((w.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8);
                out.push((w.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8);
            }
            out
        }
    }

    /// What the demo hears around `centre_hz`, which is to be near 121 MHz.
    pub fn demo(fs: f64, centre_hz: f64) -> Band {
        let voice = |hz: f64, on: &[(f64, f64)], cycle_s: f64, level: f32, seed: u64| Station {
            offset_hz: hz - centre_hz,
            on: on.to_vec(),
            cycle_s,
            audio: crate::am::synth_voice(RATE, 7.3, seed),
            level,
            depth: 0.8,
        };
        let acars = Station { offset_hz: 121.55e6 - centre_hz, on: vec![(6.0, 6.6)], cycle_s: 11.0, audio: acars_audio(1300, 5), level: 0.05, depth: 0.7 };
        let stations = vec![
            voice(120.6e6, &[(2.0, 5.0), (5.8, 8.0)], 21.0, 0.06, 1),
            voice(121.4e6 + 25_000.0 / 3.0, &[(10.5, 13.5), (14.2, 16.0)], 19.0, 0.03, 2),
            voice(120.15e6, &[(0.0, 1e9)], 1e9, 0.04, 3),
            acars,
        ];
        Band::new(fs, stations, 0.02, 11)
    }

    /// ACARS's sound: 2400 bit/s on 1200 and 2400 Hz without a jump of phase, of `bits` random ones after 128 ones.
    pub fn acars_audio(bits: usize, seed: u64) -> Vec<f32> {
        let mut rng = seed | 1;
        let mut ph = 0f64;
        (0..128 + bits)
            .flat_map(|i| {
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let one = i < 128 || rng >> 63 == 1;
                (0..10)
                    .map(|_| {
                        ph += if one { 2400.0 } else { 1200.0 } / RATE;
                        (2.0 * std::f64::consts::PI * ph).sin() as f32
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{Band, RATE, Station, acars_audio};
    use super::*;
    use crate::am::synth_voice;

    const FS: f64 = 2.5e6;
    const CENTRE: f64 = 121.004e6;

    fn voice(hz: f64, on: &[(f64, f64)], cycle_s: f64, level: f32, seed: u64) -> Station {
        Station { offset_hz: hz - CENTRE, on: on.to_vec(), cycle_s, audio: synth_voice(RATE, 6.0, seed), level, depth: 0.8 }
    }

    /// Runs `band` for `seconds`; the sound, and what was playing at the end of each 0.1 s.
    fn run(a: &mut Airband, band: &mut Band, seconds: f64) -> (Vec<f32>, Vec<Option<f64>>) {
        run_at(a, band, FS, seconds)
    }

    fn run_at(a: &mut Airband, band: &mut Band, fs: f64, seconds: f64) -> (Vec<f32>, Vec<Option<f64>>) {
        let (mut audio, mut played) = (Vec::new(), Vec::new());
        for _ in 0..(seconds * 10.0) as usize {
            // pieces that end anywhere
            let tenth = fs as usize / 10;
            for n in [tenth / 3 + 1, tenth - tenth / 3 - 1] {
                audio.extend(a.push(&band.next(n)));
            }
            played.push(a.playing());
        }
        (audio, played)
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn plays_the_channel_somebody_speaks_on() {
        // an answer 1 s after the call, on the same channel; meanwhile another channel, which gets its turn afterwards
        let stations = vec![
            voice(120.7e6, &[(1.0, 3.0), (4.0, 5.5)], 100.0, 0.05, 1),
            voice(121.7e6 + STEP_HZ, &[(2.0, 10.0)], 100.0, 0.02, 2),
        ];
        let mut band = Band::new(FS, stations, 0.02, 7);
        let mut a = Airband::new(FS, CENTRE, 118e6, 137e6);
        let (audio, played) = run(&mut a, &mut band, 12.0);
        assert!((audio.len() as f64 - 12.0 * AUDIO_RATE).abs() < 2.0 * LOOK_AUDIO as f64);
        let at = |t: f64| played[(t * 10.0) as usize];
        assert_eq!((at(0.5), at(1.6), at(3.6), at(5.0)), (None, Some(120.7e6), Some(120.7e6), Some(120.7e6)));
        assert_eq!((at(8.5), at(11.9)), (Some(121_708_333.0), Some(121_708_333.0)));
        let sound = |from: f64, to: f64| rms(&audio[(from * AUDIO_RATE) as usize..((to * AUDIO_RATE) as usize).min(audio.len())]);
        // silence before, the call from its first moment (0.3 s late), silence in between and no burst of noise after it
        assert!(sound(0.0, 1.2) == 0.0 && sound(1.35, 2.9) > 0.05 && sound(3.3, 4.2) < 0.01, "{} {} {}", sound(0.0, 1.2), sound(1.35, 2.9), sound(3.3, 4.2));
        assert!(sound(4.4, 5.6) > 0.05 && sound(8.2, 10.0) > 0.05 && sound(10.4, 12.0) == 0.0);
        let heard = a.take_heard();
        assert_eq!(heard.iter().map(|h| h.hz).collect::<Vec<_>>(), [120.7e6, 120.7e6, 121_708_333.0], "{heard:?}");
        assert!((heard[0].seconds - 2.0).abs() < 0.2 && (heard[2].seconds - 8.0).abs() < 0.2 && heard.iter().all(|h| !h.steady && h.db > 15.0), "{heard:?}");
    }

    #[test]
    fn what_comes_out_is_what_was_said() {
        let audio_in = synth_voice(RATE, 6.0, 3);
        let mut band = Band::new(FS, vec![voice(120.4e6, &[(1.0, 6.0)], 100.0, 0.03, 3)], 0.02, 5);
        let mut a = Airband::new(FS, CENTRE, 118e6, 137e6);
        let (out, _) = run(&mut a, &mut band, 6.0);
        // the best match over delays of up to half a second
        let seg = &out[(3.0 * AUDIO_RATE) as usize..(4.5 * AUDIO_RATE) as usize];
        let best = (0..(0.5 * AUDIO_RATE) as usize)
            .map(|d| {
                let want: Vec<f32> = (0..seg.len()).map(|i| audio_in[(((3.0 * AUDIO_RATE) as usize + i - d) as f64 / AUDIO_RATE * RATE) as usize]).collect();
                seg.iter().zip(&want).map(|(a, b)| a * b).sum::<f32>() / (rms(seg) * rms(&want) * seg.len() as f32)
            })
            .fold(0f32, f32::max);
        assert!(best > 0.9, "{best}");
    }

    #[test]
    fn data_steady_carriers_and_what_was_on_before_stay_out_of_the_speaker() {
        let acars = |hz: f64, on: Vec<(f64, f64)>, seed| Station { offset_hz: hz - CENTRE, on, cycle_s: 1.9, audio: acars_audio(1600, seed), level: 0.05, depth: 0.7 };
        let stations = vec![
            // a message every two seconds; a bare carrier, as the radio's own; an ATIS; a talk under way at the start
            acars(121.5e6 + STEP_HZ, vec![(0.5, 1.2)], 1),
            Station { offset_hz: 120.25e6 - CENTRE, on: vec![(0.0, 1e9)], cycle_s: 1e9, audio: vec![0.0; 10], level: 0.05, depth: 0.0 },
            voice(120.5e6, &[(0.0, 1e9)], 1e9, 0.05, 4),
            voice(121.8e6, &[(0.0, 3.0), (3.5, 5.0)], 1e9, 0.05, 5),
        ];
        let mut band = Band::new(FS, stations, 0.02, 9);
        let mut a = Airband::new(FS, CENTRE, 118e6, 137e6);
        let (_, played) = run(&mut a, &mut band, 7.0);
        assert!(played[..35].iter().all(|p| p.is_none()), "{played:?}");
        assert_eq!(played[45], Some(121.8e6));
        assert!(played.iter().flatten().all(|&hz| hz == 121.8e6), "{played:?}");
        // the ATIS is told once it has gone on for long, the bare carrier never
        run(&mut a, &mut band, 44.0);
        let steady: Vec<Heard> = a.take_heard().into_iter().filter(|h| h.steady).collect();
        assert_eq!(steady.iter().map(|h| h.hz).collect::<Vec<_>>(), [120.5e6]);
        assert_eq!(a.playing(), None);
    }

    #[test]
    fn no_data_and_no_bare_carrier_passes_for_a_voice() {
        // a narrow stream, so that there can be many of them
        let (fs, centre) = (FS / 8.0, 131.504e6);
        for seed in 0..12u64 {
            let len = 0.3 + 0.17 * seed as f64;
            let on = vec![(1.0, 1.0 + len), (2.8, 2.8 + len)];
            let level = 0.02 + 0.01 * (seed % 5) as f32;
            let acars = Station { offset_hz: 131.45e6 - centre + 60.0 * seed as f64, on: on.clone(), cycle_s: 5.3, audio: acars_audio(4000, seed), level, depth: 0.5 + 0.03 * seed as f32 };
            let bare = Station { offset_hz: 131.575e6 - centre, on, cycle_s: 4.7, audio: vec![0.0; 10], level, depth: 0.0 };
            let mut a = Airband::new(fs, centre, 118e6, 137e6);
            let (_, played) = run_at(&mut a, &mut Band::new(fs, vec![acars, bare], 0.03, seed + 1), fs, 30.0);
            let heard = a.take_heard();
            assert!(heard.is_empty() && played.iter().all(|&p| p != Some(131.45e6)), "seed {seed}: {heard:?}");
        }
    }

    #[test]
    fn a_strong_station_has_no_ghosts() {
        let (fs, centre) = (FS / 8.0, 131.504e6);
        for seed in 0..4u64 {
            let mut v = voice(131.45e6, &[(1.0, 4.0)], 100.0, 0.9, 40 + seed);
            v.offset_hz = 131.45e6 - centre;
            // clipped, and with one of its halves 1% too loud
            let mut band = Band::new(fs, vec![v], 0.01, seed + 1);
            let mut a = Airband::new(fs, centre, 118e6, 137e6);
            for _ in 0..50 {
                let mut x = band.next(fs as usize / 10);
                x.iter_mut().step_by(2).for_each(|i| *i = (*i as i8 as f32 * 0.98).round() as i8 as u8);
                a.push(&x);
            }
            assert_eq!(a.take_heard().iter().map(|h| h.hz).collect::<Vec<_>>(), [131.45e6], "seed {seed}");
        }
    }

    #[test]
    fn short_words_of_many_voices_are_heard() {
        let (fs, centre) = (FS / 8.0, 131.504e6);
        for seed in 0..12u64 {
            let mut v = voice(131.45e6, &[(1.0, 2.0), (3.0, 3.8), (5.0, 7.0)], 100.0, 0.03, 20 + seed);
            v.offset_hz = 131.45e6 - centre;
            let mut a = Airband::new(fs, centre, 118e6, 137e6);
            run_at(&mut a, &mut Band::new(fs, vec![v], 0.03, seed + 1), fs, 9.0);
            assert_eq!(a.take_heard().len(), 3, "seed {seed}");
        }
    }

    #[test]
    fn a_skipped_channel_makes_room_for_the_next() {
        let stations = vec![voice(120.7e6, &[(1.0, 8.0)], 100.0, 0.05, 1), voice(121.7e6, &[(1.2, 8.0)], 100.0, 0.02, 2)];
        let mut band = Band::new(FS, stations, 0.02, 7);
        let mut a = Airband::new(FS, CENTRE, 118e6, 137e6);
        run(&mut a, &mut band, 3.0);
        assert_eq!(a.playing(), Some(120.7e6));
        a.skip(&[120.7e6]);
        let (audio, played) = run(&mut a, &mut band, 1.0);
        assert!(played.iter().all(|&p| p == Some(121.7e6)) && rms(&audio) > 0.03, "{played:?}");
        a.skip(&[]);
    }

    #[test]
    fn noise_and_wide_signals_open_nothing() {
        // VDL2's power lies evenly over its channel: here noise as wide
        let mut rng = 5u64;
        let mut noise = move || {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (rng >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        };
        let n = (FS * 3.0) as usize;
        let white: Vec<Complex32> = (0..n / 100).map(|_| Complex32::new(noise(), noise())).collect();
        let mut narrow = Vec::new();
        ComplexDecimator::new(lowpass(41, 5e3, FS / 100.0), 1).process(&white, &mut narrow);
        let step = 2.0 * std::f64::consts::PI * 200e3 / FS;
        let cs8: Vec<u8> = (0..n)
            .flat_map(|i| {
                let (k, f) = (i / 100, (i % 100) as f32 / 100.0);
                let s = narrow[k.min(narrow.len() - 2)] * (1.0 - f) + narrow[(k + 1).min(narrow.len() - 1)] * f;
                let v = s * Complex32::from_polar(0.1, (step * i as f64 % (2.0 * std::f64::consts::PI)) as f32) + Complex32::new(noise(), noise()) * 0.05;
                [(v.re * 128.0).round() as i8 as u8, (v.im * 128.0).round() as i8 as u8]
            })
            .collect();
        let mut a = Airband::new(FS, CENTRE, 118e6, 137e6);
        let audio = a.push(&cs8);
        assert!(audio.iter().all(|&v| v == 0.0) && a.take_heard().is_empty() && a.playing().is_none());
    }

    #[test]
    fn a_bad_clock_still_gives_the_channel() {
        // 1.5 kHz off, as a transmitter may be, and weak: 8 dB over the noise of its channel
        let noise = 0.02f32;
        let level = (2.0 * noise * noise * (8e3 / FS) as f32 * 6.3).sqrt();
        let mut s = voice(121.3e6, &[(1.0, 5.0)], 100.0, level, 6);
        s.offset_hz += 1500.0;
        let mut a = Airband::new(FS, CENTRE, 118e6, 137e6);
        run(&mut a, &mut Band::new(FS, vec![s], noise, 3), 6.0);
        let heard = a.take_heard();
        assert!(heard.len() == 1 && heard[0].hz == 121.3e6 && heard[0].seconds > 3.5, "{heard:?}");
    }

    /// Prints how long a second of the whole band takes.
    #[test]
    #[ignore]
    fn speed() {
        let fs = 20e6;
        let mut band = Band::new(fs, vec![voice(120.7e6, &[(0.1, 8.0)], 100.0, 0.05, 1), voice(121.7e6, &[(0.1, 8.0)], 100.0, 0.02, 2)], 0.02, 7);
        let x = band.next(20_000_000);
        let mut a = Airband::new(fs, 127.504e6, 118e6, 137e6);
        for n in [16_000, 16_384] {
            let f = FftPlanner::new().plan_fft_forward(n);
            let (mut b, mut s) = (vec![Complex32::new(1.0, 0.5); n], vec![Complex32::default(); f.get_inplace_scratch_len()]);
            let t = std::time::Instant::now();
            (0..1600).for_each(|_| f.process_with_scratch(&mut b, &mut s));
            println!("{n}: {:?} for 1600", t.elapsed());
        }
        let t = std::time::Instant::now();
        a.push(&x);
        println!("{:?}, playing {:?}", t.elapsed(), a.playing());
    }
}
