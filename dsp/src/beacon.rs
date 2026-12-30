//! What the beacons that call satellites send alike, the distress beacons of Cospas-Sarsat (sarsat.rs) and the platforms of
//! Argos (argos.rs): 160 ms of bare carrier, then 400 bit/s in two phases, 1.1 rad to either side of the carrier, each bit
//! there and back (biphase-L), and the same 24 bits to begin with. Carriers that appear in a band of some 100 kHz are
//! found, and what follows them is cut into bits.

use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::narrow::Narrow;

/// The bits before the message.
pub(crate) const HEAD: usize = 24;
/// 15 ones to find the bits by, then nine to find the message by.
pub(crate) const SYNC: [u8; HEAD] = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 1, 0, 1, 1, 1, 1];

/// The rate of the whole band.
pub(crate) const RATE: usize = 120_000;
/// The spectra that carriers are looked for in: 10 ms each, twice as often.
const WINDOW: usize = RATE / 100;
const HOP: usize = WINDOW / 2;
/// A carrier has to last for so many of them, of the 31 that fit in 160 ms.
const LASTS: usize = 22;
/// How many times stronger than the noise it has to be on average.
const STANDS: f32 = 4.0;

/// The rate of one beacon, twelve samples a bit, and what is left of the band around it.
const FINE: f64 = 4800.0;
const BY: usize = RATE / FINE as usize;
const HALF_HZ: f64 = 1300.0;
const BIT_S: f64 = 1.0 / 400.0;
pub(crate) const CARRIER_S: f64 = 0.16;
/// How far off a beacon's clock may be, and more.
const CLOCK: f64 = 0.012;

/// A kind of beacon.
pub(crate) trait Kind {
    /// What its burst says.
    type Message;
    /// The middle of its band.
    const MIDDLE_HZ: f64;
    /// The bits that a burst may begin with.
    const SYNCS: &'static [[u8; HEAD]];
    /// The bits of the shortest burst and of the longest, with these.
    const SHORT: usize;
    const LONG: usize;
    /// The longest burst, and what is around it in the piece that is read.
    const PIECE_S: f64;

    /// None for what no beacon sends.
    fn read(cut: Cut) -> Option<Self::Message>;
}

/// A burst cut into bits.
pub(crate) struct Cut {
    /// Which of the syncs it began with, and how many of the sync's bits were wrong.
    pub sync: usize,
    pub off: usize,
    /// From the sync on: as many as the longest burst has, or fewer at the end of the piece.
    pub bits: Vec<u8>,
    /// How far the phase swung for a bit, from `AROUND` bits before the sync to as many after the longest burst.
    swings: Vec<f64>,
}

const AROUND: usize = 40;

impl Cut {
    /// How far the phase swung in some bits on average, counted from the sync: next to nothing in the bare carrier before
    /// it, and nothing after the burst.
    pub fn swing(&self, from: isize, to: isize) -> f64 {
        let at = |k: isize| ((k + AROUND as isize).max(0) as usize).min(self.swings.len());
        let part = &self.swings[at(from)..at(to)];
        part.iter().sum::<f64>() / part.len().max(1) as f64
    }

    /// The least that it swung in one of them.
    pub fn least(&self, from: usize, to: usize) -> f64 {
        self.swings[from + AROUND..to + AROUND].iter().copied().fold(f64::MAX, f64::min)
    }
}

/// One burst read.
pub(crate) struct Burst<M> {
    pub message: M,
    pub hz: f64,
    /// The strength against the noise in the same 100 Hz, dB.
    pub db: f32,
    /// When it began, in samples of the band.
    pub at: u64,
}

/// Reads the burst whose carrier is near `hz` (off the middle) in a piece of the band: the message, the carrier's own
/// frequency and when it began, s.
fn burst<K: Kind>(x: &[Complex32], hz: f64) -> Option<(K::Message, f64, f64)> {
    let mut x = x.to_vec();
    Mixer::new(hz, RATE as f64).process(&mut x);
    let taps = lowpass(8 * BY, HALF_HZ, RATE as f64);
    let late = (taps.len() - 1) as f64 / 2.0 / BY as f64;
    let mut y = Vec::new();
    ComplexDecimator::new(taps, BY).process(&x, &mut y);
    // the carrier's phase from the mean of eight bits around: what the data adds to it cancels out within a bit
    let sum: Vec<Complex64> = std::iter::once(Complex64::default()).chain(y.iter().scan(Complex64::default(), |s, v| { *s += Complex64::new(v.re as f64, v.im as f64); Some(*s) })).collect();
    let n = y.len();
    let half = (4.0 * BIT_S * FINE) as usize;
    let side: Vec<f64> = (0..n)
        .map(|i| {
            let mean = sum[(i + half).min(n)] - sum[i.saturating_sub(half)];
            (Complex64::new(y[i].re as f64, y[i].im as f64) * mean.conj()).im / (mean.norm() + 1e-12)
        })
        .collect();
    let level: Vec<f64> = std::iter::once(0.0).chain(side.iter().scan(0.0, |s, v| { *s += v; Some(*s) })).collect();
    let upto = |t: f64| {
        let t = t.clamp(0.0, n as f64 - 1e-6);
        level[t as usize] + (level[(t as usize + 1).min(n)] - level[t as usize]) * t.fract()
    };
    // a one goes ahead of the carrier first, then behind it
    let bit = |start: f64, long: f64, k: isize| {
        let a = start + k as f64 * long;
        2.0 * upto(a + long / 2.0) - upto(a) - upto(a + long)
    };
    let nominal = BIT_S * FINE;
    let last = n as f64 - K::SHORT as f64 * nominal * (1.0 - CLOCK);
    // the best place for each sync, and for each the wrong way round (a radio may have the band mirrored). Data may look
    // like the one that wasn't sent, so the message decides between them
    let mut places: Vec<(f64, f64, f64, usize)> = Vec::new();
    for (which, sync) in K::SYNCS.iter().enumerate() {
        let mut best = [(0.0f64, 0.0, nominal, which); 2];
        for clock in [-0.008, 0.0, 0.008] {
            let long = nominal * (1.0 + clock);
            for k in 0..(last.max(0.0) as usize) {
                let fit: f64 = sync.iter().enumerate().map(|(i, &s)| if s == 1 { bit(k as f64, long, i as isize) } else { -bit(k as f64, long, i as isize) }).sum();
                let b = &mut best[(fit < 0.0) as usize];
                if fit.abs() > b.0.abs() {
                    *b = (fit, k as f64, long, which);
                }
            }
        }
        places.extend(best);
    }
    places.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
    places.into_iter().find_map(|(fit, near, near_long, sync)| {
        // the clock and the beginning by all the bits of a short message
        let (mut start, mut long, mut most) = (near, near_long, 0.0);
        for c in -12..=12 {
            let l = nominal * (1.0 + c as f64 / 12.0 * CLOCK);
            for k in -8..=8 {
                let s = near + k as f64 * 0.5;
                let all: f64 = (0..K::SHORT as isize).map(|i| bit(s, l, i).abs()).sum();
                if all > most {
                    (start, long, most) = (s, l, all);
                }
            }
        }
        let way = fit.signum();
        let room = ((n as f64 - start) / long + 0.2) as usize;
        let bits: Vec<u8> = (0..K::LONG.min(room)).map(|i| (bit(start, long, i as isize) * way > 0.0) as u8).collect();
        if bits.len() < K::SHORT {
            return None;
        }
        let off = K::SYNCS[sync].iter().zip(&bits).filter(|(s, b)| s != b).count();
        let swings = (-(AROUND as isize)..(K::LONG + AROUND) as isize).map(|k| bit(start, long, k).abs()).collect();
        let message = K::read(Cut { sync, off, bits, swings })?;
        // the carrier's own frequency, by how the phase of the mean turns through the burst
        let at = |i: usize| sum[(i + half).min(n)] - sum[i.saturating_sub(half)];
        let (from, to) = ((start as usize + half).min(n - 1), ((start + (K::SHORT - 8) as f64 * long) as usize).min(n - 1));
        let turned: Complex64 = (from..to).step_by(half).map(|i| at(i + half) * at(i).conj()).sum();
        let hz = hz + turned.arg() / TAU * FINE / half as f64;
        Some((message, hz, (start - late) / FINE - CARRIER_S))
    })
}

/// The band of a kind of beacon, from a stream tuned to `center_hz`.
pub(crate) fn band<K: Kind>(fs: f64, center_hz: f64) -> Narrow {
    Narrow::new(fs, K::MIDDLE_HZ - center_hz, RATE, 0.0)
}

/// Looks for carriers that appear, and reads what follows them.
pub(crate) struct Finder<K: Kind> {
    kind: std::marker::PhantomData<K>,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// The power of each frequency in the last spectra, and its sum.
    rows: VecDeque<Vec<f32>>,
    sums: Vec<f32>,
    /// The next spectrum's first sample.
    at: u64,
    /// The sample until which something is on each frequency.
    held: Vec<u64>,
    /// What to read, once all of it is there: the first sample, the frequency and the strength.
    due: Vec<(u64, f64, f32)>,
}

impl<K: Kind> Finder<K> {
    pub fn new() -> Self {
        let window = (0..WINDOW).map(|i| (0.5 - 0.5 * (TAU * (i as f64 + 0.5) / WINDOW as f64).cos()) as f32).collect();
        Self { kind: std::marker::PhantomData, fft: FftPlanner::new().plan_fft_forward(WINDOW), window, rows: VecDeque::new(), sums: vec![0.0; WINDOW], at: 0, held: vec![0; WINDOW], due: Vec::new() }
    }

    pub fn push(&mut self, narrow: &mut Narrow) -> Vec<Burst<K::Message>> {
        while self.at + WINDOW as u64 <= narrow.all() {
            let mut x = narrow.piece(self.at, WINDOW);
            x.iter_mut().zip(&self.window).for_each(|(v, w)| *v *= w);
            self.fft.process(&mut x);
            let row: Vec<f32> = x.iter().map(|v| v.norm_sqr()).collect();
            self.sums.iter_mut().zip(&row).for_each(|(s, v)| *s += v);
            self.rows.push_back(row);
            if self.rows.len() > LASTS {
                let old = self.rows.pop_front().unwrap();
                self.sums.iter_mut().zip(&old).for_each(|(s, v)| *s -= v);
            }
            self.at += HOP as u64;
            if self.rows.len() == LASTS {
                self.look();
            }
        }
        let all = narrow.all();
        let long = (K::PIECE_S * RATE as f64) as usize;
        let ready: Vec<_> = self.due.extract_if(.., |d| d.0 + long as u64 <= all).collect();
        let out = ready
            .into_iter()
            .filter_map(|(from, hz, db)| burst::<K>(&narrow.piece(from, long), hz).map(|(message, off, at_s)| Burst { message, hz: K::MIDDLE_HZ + off, db, at: (from as f64 + at_s * RATE as f64).max(0.0) as u64 }))
            .collect();
        let keep = self.due.iter().map(|d| d.0).min().unwrap_or(self.at).min(self.at.saturating_sub(((LASTS + 12) * HOP) as u64));
        narrow.drop_before(keep);
        out
    }

    /// Carriers that weren't there before.
    fn look(&mut self) {
        // within the band and a little more, by the frequencies' order from the lowest
        let reach = (56e3 / (RATE as f64 / WINDOW as f64)) as i64;
        let bin = |k: i64| k.rem_euclid(WINDOW as i64) as usize;
        let mut sorted: Vec<f32> = (-reach..=reach).map(|k| self.sums[bin(k)]).collect();
        let half = sorted.len() / 2;
        let floor = *sorted.select_nth_unstable_by(half, f32::total_cmp).1 + 1e-20;
        for k in -reach..=reach {
            let v = self.sums[bin(k)] / floor;
            if self.held[bin(k)] > self.at {
                if v > STANDS / 2.0 {
                    self.held[bin(k)] = self.held[bin(k)].max(self.at + HOP as u64 + 1);
                }
                continue;
            }
            // the highest around, and in each spectrum of the time, not a crackle in some of them
            let top = || (1..=8).all(|d| self.sums[bin(k)] >= self.sums[bin(k - d)] && self.sums[bin(k)] > self.sums[bin(k + d)]);
            let steady = || self.rows.iter().filter(|r| r[bin(k)] * LASTS as f32 > 0.25 * self.sums[bin(k)]).count() >= LASTS - 3;
            if v < STANDS || !top() || !steady() {
                continue;
            }
            // its data will be on the frequencies beside it
            (k - 8..=k + 8).for_each(|d| self.held[bin(d)] = self.at + (K::PIECE_S * RATE as f64) as u64);
            let (a, b, c) = (self.sums[bin(k - 1)].ln(), self.sums[bin(k)].ln(), self.sums[bin(k + 1)].ln());
            let finer = (0.5 * (a - c) / (a - 2.0 * b + c)).clamp(-0.5, 0.5);
            let hz = (k as f64 + finer as f64) * RATE as f64 / WINDOW as f64;
            let from = self.at.saturating_sub(((LASTS + 10) * HOP) as u64);
            self.due.push((from, hz, 10.0 * (v - 1.0).max(0.1).log10()));
        }
    }
}

/// A beacon's burst at `offset_hz` of a stream of `fs`: the carrier, then the bits. `clock`: how many times faster they
/// come than they should.
pub fn modulate(bits: &[u8], fs: f64, offset_hz: f64, clock: f64, amp: f32) -> Vec<Complex32> {
    const SWING: f64 = 1.1;
    const RISE_S: f64 = 150e-6;
    let n = ((CARRIER_S + bits.len() as f64 * BIT_S / clock) * fs) as usize;
    let half = BIT_S / 2.0 / clock;
    // the phase during each half of a bit, none before the first and after the last
    let phase = |k: i64| match usize::try_from(k).ok().and_then(|k| bits.get(k / 2).map(|b| (*b == 1) == (k % 2 == 0))) {
        Some(ahead) => if ahead { SWING } else { -SWING },
        None => 0.0,
    };
    (0..n)
        .map(|i| {
            let t = i as f64 / fs;
            let x = (t - CARRIER_S) / half;
            let k = x.floor();
            let into = ((x - k) * half / RISE_S).min(1.0);
            let p = phase(k as i64 - 1) + (phase(k as i64) - phase(k as i64 - 1)) * into;
            Complex32::from_polar(amp, ((TAU * (offset_hz * t).fract()) + p) as f32)
        })
        .collect()
}
