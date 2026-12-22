//! Pulse radars. A radar sends short pulses a few hundred to a few thousand times a second (its PRF; many switch
//! between a few intervals, a stagger, so that far echoes do not fold back), and its antenna turns: the pulses come in
//! strong once a turn, for the few milliseconds the beam points this way, and weak in between, from its sidelobes.
//! The radio worker streams several seconds through `Detector`, which keeps only the pulses (when, how wide, how far
//! over the noise); `report` finds the interval between them, their width and the turn of the antenna, and from these
//! the kind of radar: an airport's or an airway's surveillance radar, a ship's or a harbour's, a weather radar, or the
//! interrogator of a secondary radar on 1030 MHz (pulses 8 µs apart for mode A, 21 µs for C, a long one for S).
//! Nothing in a radar's pulses names it, so the kind comes from these features; the frequency only rules out kinds that
//! work nowhere in the world on it (ships' radars, say, only between 2.9 and 3.1 GHz of what a HackRF hears).

use rustfft::num_complex::Complex32;
use serde::Serialize;

/// A pulse: its leading edge (µs from the start), its width at half its power (µs), and its peak over the noise (dB).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pulse {
    pub t_us: f64,
    pub width_us: f32,
    pub level_db: f32,
}

/// The pulses of one capture.
#[derive(Clone, Debug, Default)]
pub struct Capture {
    pub pulses: Vec<Pulse>,
    pub seconds: f64,
    /// More pulses came than are kept: a continuous signal rather than a radar.
    pub overflow: bool,
}

/// Samples whose noise floor is measured together.
const BLOCK: usize = 1 << 16;
/// A pulse stands this far over the noise.
const THRESHOLD_DB: f32 = 12.0;
/// More than a radar sends in a capture (10 s at a PRF of 20 kHz).
const MAX_PULSES: usize = 200_000;
/// Longer is not a radar's pulse (the compressed pulses of solid-state radars last up to ~100 µs).
const MAX_WIDTH_US: f64 = 250.0;

/// Finds pulses in IQ streamed to it in pieces.
pub struct Detector {
    fs: f64,
    /// Samples handled so far.
    n: u64,
    pending: Vec<f32>,
    /// Powers of the pulse in progress (dips in it as zeros), and where it began.
    run: Vec<f32>,
    start: u64,
    quiet: usize,
    /// Samples under the threshold that end a pulse.
    gap: usize,
    long: bool,
    floor: f32,
    pulses: Vec<Pulse>,
    overflow: bool,
}

impl Detector {
    pub fn new(fs: f64) -> Self {
        Self {
            fs,
            n: 0,
            pending: Vec::new(),
            run: Vec::new(),
            start: 0,
            quiet: 0,
            gap: ((0.3e-6 * fs).round() as usize).max(2),
            long: false,
            floor: 1.0,
            pulses: Vec::new(),
            overflow: false,
        }
    }

    /// Interleaved signed 8-bit IQ, as the radios give it.
    pub fn push_cs8(&mut self, cs8: &[u8]) {
        let n = cs8.len() / 2;
        if n == 0 {
            return;
        }
        // HackRF's DC offset
        let (mut si, mut sq) = (0i64, 0i64);
        for c in cs8.chunks_exact(2) {
            si += c[0] as i8 as i64;
            sq += c[1] as i8 as i64;
        }
        let (mi, mq) = (si as f32 / n as f32, sq as f32 / n as f32);
        self.pending.extend(cs8.chunks_exact(2).map(|c| {
            let (i, q) = (c[0] as i8 as f32 - mi, c[1] as i8 as f32 - mq);
            i * i + q * q
        }));
        self.drain(BLOCK);
    }

    pub fn push(&mut self, iq: &[Complex32]) {
        self.pending.extend(iq.iter().map(|v| v.norm_sqr()));
        self.drain(BLOCK);
    }

    /// Samples taken so far.
    pub fn samples(&self) -> u64 {
        self.n + self.pending.len() as u64
    }

    pub fn finish(mut self) -> Capture {
        self.drain(1);
        if !self.run.is_empty() {
            self.end_pulse();
        }
        Capture { seconds: self.n as f64 / self.fs, pulses: self.pulses, overflow: self.overflow }
    }

    fn drain(&mut self, at_least: usize) {
        while self.pending.len() >= at_least.max(1) {
            let k = self.pending.len().min(BLOCK);
            let block: Vec<f32> = self.pending.drain(..k).collect();
            self.block(&block);
        }
    }

    fn block(&mut self, p: &[f32]) {
        if p.len() >= 1024 {
            let mut some: Vec<f32> = p.iter().step_by(4).copied().collect();
            let mid = some.len() / 2;
            let (_, median, _) = some.select_nth_unstable_by(mid, f32::total_cmp);
            // the power of complex noise is exponential: its median is ln 2 of its mean
            self.floor = (*median / std::f32::consts::LN_2).max(1e-6);
        }
        let thr = self.floor * 10f32.powf(THRESHOLD_DB / 10.0);
        let max_run = (MAX_WIDTH_US * 1e-6 * self.fs) as usize;
        for (i, &v) in p.iter().enumerate() {
            if v > thr {
                if self.run.is_empty() {
                    self.start = self.n + i as u64;
                }
                for _ in 0..self.quiet {
                    self.run.push(0.0);
                }
                self.quiet = 0;
                self.run.push(v);
                if self.run.len() > max_run {
                    self.long = true;
                    self.run.truncate(1);
                }
            } else if !self.run.is_empty() {
                self.quiet += 1;
                if self.quiet > self.gap {
                    self.end_pulse();
                }
            }
        }
        self.n += p.len() as u64;
    }

    fn end_pulse(&mut self) {
        let peak = self.run.iter().copied().fold(0.0, f32::max);
        if !self.long {
            if self.pulses.len() < MAX_PULSES {
                let width = self.run.iter().filter(|&&v| v >= peak / 2.0).count();
                self.pulses.push(Pulse {
                    t_us: self.start as f64 / self.fs * 1e6,
                    width_us: (width as f64 / self.fs * 1e6) as f32,
                    level_db: 10.0 * (peak / self.floor).log10(),
                });
            } else {
                self.overflow = true;
            }
        }
        self.run.clear();
        self.quiet = 0;
        self.long = false;
    }
}

impl Capture {
    /// For the way from the radio worker to the analysis: seconds (f64), overflow and count (u32), then each pulse's
    /// time (f64), width and level (f32), little-endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(16 + 16 * self.pulses.len());
        b.extend(self.seconds.to_le_bytes());
        b.extend((self.overflow as u32).to_le_bytes());
        b.extend((self.pulses.len() as u32).to_le_bytes());
        for p in &self.pulses {
            b.extend(p.t_us.to_le_bytes());
            b.extend(p.width_us.to_le_bytes());
            b.extend(p.level_db.to_le_bytes());
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let f64_at = |i: usize| b.get(i..i + 8).map(|s| f64::from_le_bytes(s.try_into().unwrap()));
        let u32_at = |i: usize| b.get(i..i + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap()));
        let f32_at = |i: usize| b.get(i..i + 4).map(|s| f32::from_le_bytes(s.try_into().unwrap()));
        let seconds = f64_at(0)?;
        let overflow = u32_at(8)? != 0;
        let n = u32_at(12)? as usize;
        if b.len() < 16 + 16 * n {
            return None;
        }
        let pulses = (0..n)
            .map(|k| {
                let i = 16 + 16 * k;
                Pulse { t_us: f64_at(i).unwrap(), width_us: f32_at(i + 8).unwrap(), level_db: f32_at(i + 12).unwrap() }
            })
            .collect();
        Some(Self { pulses, seconds, overflow })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// "surveillance", "marine", "weather", "ssr", or "radar" when the features say no more.
    pub kind: &'static str,
    /// Transmissions found (pulses within 30 µs of each other count as one).
    pub pulses: u32,
    /// Transmissions a second (the PRF), from the strong ones.
    pub prf_hz: f32,
    /// The intervals it repeats, µs: one, or the values of a stagger; empty when they change at random.
    pub pri_us: Vec<f32>,
    pub jittered: bool,
    /// Width of a pulse at half its power, µs.
    pub width_us: f32,
    /// One turn of the antenna, s.
    pub rotation_s: Option<f32>,
    /// The beam came by once only: a turn takes longer than this, s.
    pub slower_than_s: Option<f32>,
    /// The pulses stayed about as strong all the time: the antenna does not turn, or the beam was never this way.
    pub steady: bool,
    /// Times the beam came by.
    pub passes: u32,
    /// Interrogation modes of a secondary radar: "A", "C", "S".
    pub modes: Vec<&'static str>,
    /// The strongest transmission over the noise, dB.
    pub peak_db: f32,
    pub seconds: f32,
}

/// Pulses this close after the first of a group belong to the same transmission, µs.
const GROUP_US: f64 = 30.0;
/// A pass of the beam: transmissions within this of the strongest, dB.
const PASS_DB: f32 = 8.0;
/// Transmissions this close to the strongest are used for the intervals, dB.
const STRONG_DB: f32 = 15.0;
/// Bins in which passes are looked for, µs.
const BIN_US: f64 = 10_000.0;

/// One transmission: its time, its strongest pulse, and what the pulses after the first say of secondary radar.
struct Tx {
    t: f64,
    level: f32,
    width: f32,
    mode_a: bool,
    mode_c: bool,
    mode_s: bool,
}

fn transmissions(pulses: &[Pulse]) -> Vec<Tx> {
    let mut out: Vec<Tx> = Vec::new();
    for p in pulses.iter().filter(|p| (p.width_us as f64) <= MAX_WIDTH_US) {
        if let Some(tx) = out.last_mut().filter(|tx| p.t_us - tx.t <= GROUP_US) {
            let after = p.t_us - tx.t;
            tx.mode_a |= (after - 8.0).abs() <= 0.6;
            tx.mode_c |= (after - 21.0).abs() <= 0.6;
            // P6, the long DPSK pulse of a mode S interrogation
            tx.mode_s |= after <= 6.0 && p.width_us >= 14.0;
            if p.level_db > tx.level {
                tx.level = p.level_db;
                tx.width = p.width_us;
            }
        } else {
            out.push(Tx { t: p.t_us, level: p.level_db, width: p.width_us, mode_a: false, mode_c: false, mode_s: p.width_us >= 14.0 });
        }
    }
    out
}

/// Passes of the beam: (first, last) transmission index ranges where they come within `db` of the strongest, and the
/// share of the capture they cover.
fn passes(tx: &[Tx], top: f32, db: f32, seconds: f64) -> (Vec<(usize, usize)>, f64) {
    let nb = (seconds * 1e6 / BIN_US).ceil().max(1.0) as usize + 1;
    let mut best = vec![f32::MIN; nb];
    for t in tx {
        let b = ((t.t / BIN_US) as usize).min(nb - 1);
        best[b] = best[b].max(t.level);
    }
    let hot: Vec<bool> = best.iter().map(|&v| v >= top - db).collect();
    let share = hot.iter().filter(|&&h| h).count() as f64 / nb as f64;
    let mut bins: Vec<(usize, usize)> = Vec::new();
    for (b, &h) in hot.iter().enumerate() {
        if !h {
            continue;
        }
        match bins.last_mut() {
            Some(last) if b - last.1 <= 3 => last.1 = b,
            _ => bins.push((b, b)),
        }
    }
    let ranges = bins
        .into_iter()
        .filter_map(|(lo, hi)| {
            let (a, b) = (lo as f64 * BIN_US, (hi + 1) as f64 * BIN_US);
            let first = tx.partition_point(|t| t.t < a);
            let last = tx.partition_point(|t| t.t < b);
            (last > first).then_some((first, last))
        })
        .collect();
    (ranges, share)
}

/// The middle of a pass: the time of its transmissions within `db` of the strongest, weighted by their power.
fn centre(tx: &[Tx], top: f32, db: f32) -> f64 {
    let (mut s, mut w) = (0.0, 0.0);
    for t in tx.iter().filter(|t| t.level >= top - db) {
        let p = 10f64.powf(t.level as f64 / 10.0);
        s += p * t.t;
        w += p;
    }
    if w > 0.0 { s / w } else { tx[0].t }
}

/// One turn, s, when every interval between the passes' middles is a whole number of the shortest one.
fn turn(centres: &[f64]) -> Option<f64> {
    if centres.len() < 2 {
        return None;
    }
    let gaps: Vec<f64> = centres.windows(2).map(|w| w[1] - w[0]).collect();
    let g0 = gaps.iter().copied().fold(f64::MAX, f64::min);
    let mut turns = 0.0;
    for g in &gaps {
        let k = (g / g0).round();
        if !(1.0..=3.0).contains(&k) || (g / k - g0).abs() > 0.06 * g0 {
            return None;
        }
        turns += k;
    }
    let s = (centres.last()? - centres.first()?) / turns / 1e6;
    (0.4..=60.0).contains(&s).then_some(s)
}

/// The intervals between consecutive strong transmissions, µs (gaps over 20 ms are the beam going away).
fn intervals(tx: &[Tx], top: f32, ranges: &[(usize, usize)], within: bool) -> Vec<f64> {
    let mut d = Vec::new();
    let mut take = |s: &[Tx]| {
        let strong: Vec<f64> = s.iter().filter(|t| t.level >= top - STRONG_DB).map(|t| t.t).collect();
        d.extend(strong.windows(2).map(|w| w[1] - w[0]).filter(|&v| (40.0..=20_000.0).contains(&v)));
    };
    if within {
        for &(a, b) in ranges {
            // a little either side: the beam's edges
            take(&tx[a.saturating_sub(40)..(b + 40).min(tx.len())]);
        }
    } else {
        take(tx);
    }
    d
}

/// The repeated intervals: (PRF, the intervals, jittered), or none when they repeat nothing.
fn repetition(d: &[f64]) -> Option<(f32, Vec<f32>, bool)> {
    if d.len() < 10 {
        return None;
    }
    let mut s = d.to_vec();
    s.sort_by(f64::total_cmp);
    let tol = |m: f64| (1.5f64).max(0.004 * m);
    // (sum, count, lowest, highest)
    let mut clusters: Vec<(f64, usize, f64, f64)> = Vec::new();
    for &v in &s {
        if let Some(c) = clusters.last_mut() {
            if v - c.0 / c.1 as f64 <= tol(c.0 / c.1 as f64) {
                c.0 += v;
                c.1 += 1;
                c.3 = v;
                continue;
            }
        }
        clusters.push((v, 1, v, v));
    }
    let most = clusters.iter().map(|c| c.1).max()?;
    let big: Vec<&(f64, usize, f64, f64)> = clusters.iter().filter(|c| c.1 * 4 >= most && c.1 >= 3).collect();
    let p_min = big.iter().map(|c| c.0 / c.1 as f64).fold(f64::MAX, f64::min);
    let keep: Vec<&&(f64, usize, f64, f64)> = big.iter().filter(|c| c.0 / c.1 as f64 <= 1.6 * p_min).collect();
    let in_range = s.iter().filter(|&&v| v >= p_min * 0.97 && v <= p_min * 1.6).count().max(1);
    let covered = keep.iter().map(|c| c.1).sum::<usize>() as f64 / in_range as f64;
    // a real interval holds still to within the clock's drift; a run of values strung together is jitter
    let tight = keep.iter().all(|c| c.3 - c.2 <= 3.0 * tol(c.0 / c.1 as f64));
    if covered >= 0.6 && tight && keep.len() <= 8 {
        let (sum, n) = keep.iter().fold((0.0, 0usize), |(s, n), c| (s + c.0, n + c.1));
        let pri: Vec<f32> = keep.iter().map(|c| ((c.0 / c.1 as f64) * 10.0).round() as f32 / 10.0).collect();
        let prf = 1e6 / (sum / n as f64);
        return (50.0..=25_000.0).contains(&prf).then_some((prf as f32, pri, false));
    }
    // jitter: the intervals stay near one value, unlike pulses that come at random
    let mean = s.iter().sum::<f64>() / s.len() as f64;
    let near = s.iter().filter(|&&v| (v - mean).abs() <= 0.15 * mean).count() as f64 / s.len() as f64;
    let sd = (s.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / s.len() as f64).sqrt();
    let prf = 1e6 / mean;
    (near >= 0.8 && sd / mean <= 0.1 && (50.0..=25_000.0).contains(&prf)).then_some((prf as f32, Vec::new(), true))
}

/// What a radar's pulses say of it, `freq_hz` being where it was heard.
pub fn report(c: &Capture, freq_hz: f64) -> Option<Report> {
    if c.overflow || c.pulses.len() < 30 {
        return None;
    }
    let tx = transmissions(&c.pulses);
    if tx.len() < 20 {
        return None;
    }
    let mut levels: Vec<f32> = tx.iter().map(|t| t.level).collect();
    levels.sort_by(f32::total_cmp);
    // the third strongest: one stray spike does not set the scale
    let top = levels[levels.len() - 3];
    let (mut ranges, share) = passes(&tx, top, PASS_DB, c.seconds);
    let steady = share >= 0.5;
    let mut rotation = None;
    if !steady && share <= 0.25 {
        let centres: Vec<f64> = ranges.iter().map(|&(a, b)| centre(&tx[a..b], top, PASS_DB)).collect();
        rotation = turn(&centres);
        if rotation.is_none() {
            // reflections off buildings make passes of their own, weaker than the beam
            let (strict, _) = passes(&tx, top, 3.0, c.seconds);
            let centres: Vec<f64> = strict.iter().map(|&(a, b)| centre(&tx[a..b], top, 3.0)).collect();
            rotation = turn(&centres);
            if rotation.is_some() || strict.len() == 1 {
                ranges = strict;
            }
        }
    }
    let rotating = rotation.is_some() || (!steady && ranges.len() == 1);
    let mut d = intervals(&tx, top, &ranges, rotating);
    if d.len() < 10 {
        d = intervals(&tx, top, &ranges, false);
    }
    let (prf, pri, jittered) = repetition(&d)?;
    let slower = (rotation.is_none() && !steady && ranges.len() == 1).then(|| {
        let at = centre(&tx[ranges[0].0..ranges[0].1], top, PASS_DB) / 1e6;
        at.max(c.seconds - at) as f32
    });
    let mut widths: Vec<f32> = tx.iter().filter(|t| t.level >= top - STRONG_DB).map(|t| t.width).collect();
    widths.sort_by(f32::total_cmp);
    let width = widths.get(widths.len() / 2).copied().unwrap_or(0.0);
    // the modes from what came in the beam: outside it a secondary radar's P2 stands over P1 and P3
    let beam: Vec<&Tx> = tx.iter().filter(|t| t.level >= top - PASS_DB).collect();
    let share_of = |f: &dyn Fn(&Tx) -> bool| beam.iter().filter(|t| f(t)).count() as f64 / beam.len().max(1) as f64;
    let mhz = freq_hz / 1e6;
    let mut modes = Vec::new();
    if (1029.0..=1031.0).contains(&mhz) {
        for (m, f) in [("A", &(|t: &Tx| t.mode_a) as &dyn Fn(&Tx) -> bool), ("C", &|t: &Tx| t.mode_c), ("S", &|t: &Tx| t.mode_s)] {
            if share_of(f) >= 0.1 {
                modes.push(m);
            }
        }
    }
    let rot = rotation.map(|r| r as f32);
    let kind = if !modes.is_empty() {
        "ssr"
    } else if marine_band(mhz) && rot.is_some_and(|r| (1.0..3.4).contains(&r)) && width <= 1.6 && (300.0..=4500.0).contains(&prf) {
        "marine"
    } else if surveillance_band(mhz) && rot.is_some_and(|r| (3.4..=13.0).contains(&r)) && (200.0..=2500.0).contains(&prf) {
        "surveillance"
    } else if weather_band(mhz) && rot.map_or(slower.is_some_and(|s| s >= 5.0), |r| r >= 10.0) && (200.0..=3500.0).contains(&prf) {
        "weather"
    } else {
        "radar"
    };
    Some(Report {
        kind,
        pulses: tx.len() as u32,
        prf_hz: prf,
        pri_us: pri,
        jittered,
        width_us: width,
        rotation_s: rot,
        slower_than_s: slower,
        steady,
        passes: ranges.len() as u32,
        modes,
        peak_db: top,
        seconds: c.seconds as f32,
    })
}

/// Ships' and harbours' radars (maritime radionavigation): 2.9–3.1 GHz, and 9.2–9.5 above a HackRF's reach.
fn marine_band(mhz: f64) -> bool {
    (2900.0..=3100.0).contains(&mhz) || (9200.0..=9500.0).contains(&mhz)
}

/// Surveillance radars of air traffic control: L band (en route) and S band (approach).
fn surveillance_band(mhz: f64) -> bool {
    (1215.0..=1400.0).contains(&mhz) || (2690.0..=3100.0).contains(&mhz)
}

/// Weather radars: S band (2.7–3.0 GHz), C band (5.25–5.85), X band.
fn weather_band(mhz: f64) -> bool {
    (2700.0..=3000.0).contains(&mhz) || (5250.0..=5850.0).contains(&mhz) || (9300.0..=9500.0).contains(&mhz)
}

/// Where pulse radars work anywhere in the world, of what the radios reach: secondary radar's interrogations, L, S
/// and C band.
pub fn in_bands(hz: f64) -> bool {
    let mhz = hz / 1e6;
    (1029.0..=1031.0).contains(&mhz) || (1215.0..=1400.0).contains(&mhz) || (2690.0..=3100.0).contains(&mhz) || (5250.0..=5850.0).contains(&mhz)
}

// ---------- synthetic radars (tests and the demo) ----------

/// A radar as it reaches the receiver.
#[derive(Clone, Debug)]
pub struct Radar {
    /// The intervals it repeats, µs: one, or a stagger.
    pub pri_us: Vec<f64>,
    /// Random change of each interval, as a share of it.
    pub jitter: f64,
    pub width_us: f64,
    /// One turn of the antenna, s; 0 for one that does not turn.
    pub rotation_s: f64,
    /// When in the capture the beam points this way, s.
    pub phase_s: f64,
    /// Width of the beam at half its power, degrees.
    pub beam_deg: f64,
    /// The sidelobes, below the beam, dB.
    pub sidelobe_db: f64,
    /// The beam over the noise, dB.
    pub peak_db: f64,
    /// A secondary radar's P3 after P1, µs (8 for mode A, 21 for C), taken in turn; P2 follows P1 by 2 µs.
    pub interrogations: Vec<f64>,
}

/// A radar of each kind as the demo and the examples have them: "surveillance" (an airport's, staggered, turning
/// every 4.8 s), "marine" (a harbour's, 1500 pulses a second, 2.5 s a turn), "weather" (two PRFs, a turn every 20 s),
/// "ssr" (a secondary radar's interrogations in modes A and C). `seed` moves the beam's moment in the capture.
pub fn demo(kind: &str, seed: u64) -> Radar {
    let atc = Radar {
        pri_us: vec![1000.0, 1080.0, 960.0, 1040.0, 1120.0],
        jitter: 0.0,
        width_us: 1.0,
        rotation_s: 4.8,
        phase_s: 1.0 + (seed % 7) as f64 * 0.4,
        beam_deg: 1.4,
        sidelobe_db: -28.0,
        peak_db: 40.0,
        interrogations: Vec::new(),
    };
    match kind {
        "marine" => Radar { pri_us: vec![666.7], width_us: 0.25, rotation_s: 2.5, beam_deg: 1.2, peak_db: 34.0, ..atc },
        "weather" => {
            let mut pri = vec![1000.0; 32];
            pri.extend([1333.3; 24]);
            Radar { pri_us: pri, width_us: 0.8, rotation_s: 20.0, beam_deg: 1.0, sidelobe_db: -30.0, phase_s: 3.0 + (seed % 3) as f64, ..atc }
        }
        "ssr" => Radar { pri_us: vec![2500.0, 2700.0, 2600.0], width_us: 0.8, beam_deg: 2.4, peak_db: 34.0, interrogations: vec![8.0, 21.0], ..atc },
        _ => atc,
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn uniform(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn gauss(&mut self) -> f64 {
        let u = self.uniform().max(1e-12);
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * self.uniform()).cos()
    }
}

/// The antenna's gain this way at `t_s`, dB below the beam.
fn gain_db(r: &Radar, t_s: f64) -> f64 {
    if r.rotation_s <= 0.0 {
        return 0.0;
    }
    let mut a = ((t_s - r.phase_s) / r.rotation_s).rem_euclid(1.0) * 360.0;
    if a > 180.0 {
        a -= 360.0;
    }
    // 3 dB down at half the beam's width
    let main = -12.0 * (a / r.beam_deg).powi(2);
    let side = r.sidelobe_db - 8.0 * (a.abs() / 180.0) + 3.0 * (a.to_radians() * 7.0).cos();
    main.max(side)
}

/// The pulses that reach the receiver: (time µs, width µs, power over the noise dB), the radar's clock `drift_ppm` off.
pub fn train(r: &Radar, seconds: f64, drift_ppm: f64, seed: u64) -> Vec<(f64, f64, f64)> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let scale = 1.0 + drift_ppm * 1e-6;
    let mut out = Vec::new();
    let mut t = rng.uniform() * r.pri_us[0];
    let mut k = 0;
    while t * scale < seconds * 1e6 {
        // scintillation of a fraction of a dB
        let level = r.peak_db + gain_db(r, t / 1e6) + 0.7 * rng.gauss();
        if r.interrogations.is_empty() {
            out.push((t * scale, r.width_us, level));
        } else {
            out.push((t * scale, 0.8, level));
            // P2 from the control antenna: under P1 in the beam, over it in the sidelobes
            out.push(((t + 2.0) * scale, 0.8, r.peak_db + r.sidelobe_db + 8.0 + 0.7 * rng.gauss()));
            out.push(((t + r.interrogations[k % r.interrogations.len()]) * scale, 0.8, level));
        }
        t += r.pri_us[k % r.pri_us.len()] * (1.0 + r.jitter * (2.0 * rng.uniform() - 1.0));
        k += 1;
    }
    out
}

/// A pulse capture as the detector would make it at `fs`: the pulses of `train` over the threshold, timed to a
/// sample. For the demo, which has no IQ to stream.
pub fn capture(r: &Radar, fs: f64, seconds: f64, seed: u64) -> Capture {
    let mut rng = Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
    let pulses = train(r, seconds, 12.0, seed)
        .into_iter()
        .filter_map(|(t, w, level)| {
            let level = level + 1.5 * rng.gauss();
            let width = (w * fs / 1e6).round().max(1.0) / fs * 1e6;
            (level as f32 >= THRESHOLD_DB).then(|| Pulse { t_us: (t * fs / 1e6).round() / fs * 1e6, width_us: width as f32, level_db: level as f32 })
        })
        .collect();
    Capture { pulses, seconds, overflow: false }
}

/// IQ of a radar as a radio would stream it, piece by piece: noise of `noise` (per component, in LSB), the radar
/// `offset_hz` off the tuning, each pulse with a phase of its own (a magnetron's).
pub struct Stream {
    fs: f64,
    offset: f64,
    noise: f64,
    /// (first sample, length in samples, amplitude) of each pulse.
    pulses: Vec<(f64, f64, f64)>,
    next: usize,
    n: u64,
    rng: Rng,
}

impl Stream {
    pub fn new(r: &Radar, fs: f64, offset_hz: f64, seconds: f64, noise: f64, drift_ppm: f64, seed: u64) -> Self {
        let pulses = train(r, seconds, drift_ppm, seed)
            .into_iter()
            .map(|(t, w, level)| (t * fs / 1e6, w * fs / 1e6, (2.0 * noise * noise * 10f64.powf(level / 10.0)).sqrt()))
            .collect();
        Self { fs, offset: offset_hz, noise, pulses, next: 0, n: 0, rng: Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1) }
    }

    pub fn cs8(&mut self, len: usize) -> Vec<u8> {
        let mut x: Vec<Complex32> = (0..len).map(|_| Complex32::new((self.noise * self.rng.gauss()) as f32, (self.noise * self.rng.gauss()) as f32)).collect();
        let (lo, hi) = (self.n as f64, (self.n + len as u64) as f64);
        while let Some(&(s, w, a)) = self.pulses.get(self.next) {
            if s >= hi {
                break;
            }
            let ph = std::f64::consts::TAU * self.rng.uniform();
            let first = s.floor().max(lo) as u64;
            let last = (s + w).ceil().min(hi) as u64;
            for k in first..last.max(first + 1) {
                // the share of the sample the pulse covers, as a filter would spread it
                let cover = ((k + 1) as f64).min(s + w) - (k as f64).max(s);
                let rot = ph + std::f64::consts::TAU * self.offset * k as f64 / self.fs;
                let i = (k - self.n) as usize;
                if i < len {
                    x[i] += Complex32::from_polar((a * cover.clamp(0.0, 1.0)) as f32, rot as f32);
                }
            }
            if s + w <= hi {
                self.next += 1;
            } else {
                break;
            }
        }
        self.n += len as u64;
        x.iter().flat_map(|v| [v.re.round().clamp(-127.0, 127.0) as i8 as u8, v.im.round().clamp(-127.0, 127.0) as i8 as u8]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atc() -> Radar {
        Radar {
            pri_us: vec![1000.0, 1080.0, 960.0, 1040.0, 1120.0],
            jitter: 0.0,
            width_us: 1.0,
            rotation_s: 4.8,
            phase_s: 1.7,
            beam_deg: 1.4,
            sidelobe_db: -28.0,
            peak_db: 42.0,
            interrogations: Vec::new(),
        }
    }

    /// The radar streamed through the detector at `fs`, in pieces as a radio gives them.
    fn heard(r: &Radar, fs: f64, offset_hz: f64, seconds: f64, noise: f64, drift_ppm: f64, seed: u64) -> Capture {
        let mut s = Stream::new(r, fs, offset_hz, seconds, noise, drift_ppm, seed);
        let mut d = Detector::new(fs);
        let piece = 262_144;
        let mut left = (fs * seconds) as usize;
        while left > 0 {
            let k = left.min(piece);
            d.push_cs8(&s.cs8(k));
            left -= k;
        }
        d.finish()
    }

    #[test]
    fn an_airports_surveillance_radar_with_its_stagger_and_turn() {
        let c = heard(&atc(), 2.4e6, 310e3, 11.0, 4.0, 18.0, 1);
        let r = report(&c, 2800e6).expect("a radar");
        assert_eq!(r.kind, "surveillance", "{r:?}");
        let rot = r.rotation_s.unwrap();
        assert!((rot - 4.8).abs() < 0.05, "{rot}");
        assert_eq!(r.pri_us.len(), 5, "{r:?}");
        assert!((r.prf_hz - 1e6 / 1040.0).abs() < 5.0, "{}", r.prf_hz);
        assert!((0.4..=1.5).contains(&r.width_us), "{}", r.width_us);
        assert!(!r.jittered && !r.steady);
    }

    #[test]
    fn a_far_radar_heard_only_in_its_beam() {
        // 20 dB at the peak: the sidelobes stay under the noise, a pass is a few dozen pulses
        let r = Radar { peak_db: 21.0, ..atc() };
        let c = heard(&r, 8e6, 1.5e6, 11.0, 3.0, -40.0, 8);
        let rep = report(&c, 1290e6).expect("a radar");
        assert_eq!(rep.kind, "surveillance", "{rep:?}");
        assert!((rep.rotation_s.unwrap() - 4.8).abs() < 0.05, "{rep:?}");
        assert!((rep.prf_hz - 1e6 / 1040.0).abs() < 5.0, "{rep:?}");
    }

    #[test]
    fn a_ships_radar_turns_fast_with_short_pulses() {
        let r = Radar { pri_us: vec![666.7], width_us: 0.25, rotation_s: 2.5, phase_s: 0.6, beam_deg: 1.2, sidelobe_db: -25.0, peak_db: 38.0, ..atc() };
        let c = heard(&r, 8e6, -1.2e6, 6.0, 3.0, -25.0, 2);
        let rep = report(&c, 3050e6).expect("a radar");
        assert_eq!(rep.kind, "marine", "{rep:?}");
        assert!((rep.rotation_s.unwrap() - 2.5).abs() < 0.03, "{rep:?}");
        assert!((rep.prf_hz - 1500.0).abs() < 3.0, "{rep:?}");
        assert!(rep.width_us <= 0.5, "{rep:?}");
        // the same radar where no ship's radar works is a radar, nothing more
        assert_eq!(report(&c, 2750e6).unwrap().kind, "radar");
    }

    #[test]
    fn a_weather_radar_comes_by_once_in_a_capture() {
        // two PRFs in blocks, as weather radars alternate them
        let mut pri = vec![1000.0; 32];
        pri.extend([1333.3; 24]);
        let r = Radar { pri_us: pri, width_us: 0.8, rotation_s: 20.0, phase_s: 3.2, beam_deg: 1.0, sidelobe_db: -30.0, peak_db: 40.0, ..atc() };
        let c = heard(&r, 2.4e6, 200e3, 10.0, 4.0, 10.0, 3);
        let rep = report(&c, 5625e6).expect("a radar");
        assert_eq!(rep.kind, "weather", "{rep:?}");
        assert!(rep.rotation_s.is_none());
        assert!(rep.slower_than_s.unwrap() >= 6.0, "{rep:?}");
        assert_eq!(rep.pri_us.len(), 2, "{rep:?}");
    }

    #[test]
    fn a_secondary_radars_interrogations_in_modes_a_and_c() {
        let r = Radar {
            pri_us: vec![2500.0, 2700.0, 2600.0],
            width_us: 0.8,
            rotation_s: 4.8,
            phase_s: 2.0,
            beam_deg: 2.4,
            sidelobe_db: -26.0,
            peak_db: 36.0,
            interrogations: vec![8.0, 21.0],
            ..atc()
        };
        let c = heard(&r, 2.4e6, -150e3, 11.0, 4.0, 30.0, 4);
        let rep = report(&c, 1030e6).expect("interrogations");
        assert_eq!(rep.kind, "ssr", "{rep:?}");
        assert_eq!(rep.modes, vec!["A", "C"]);
        assert!((rep.rotation_s.unwrap() - 4.8).abs() < 0.1, "{rep:?}");
    }

    #[test]
    fn jitter_is_still_a_radar_but_pulses_at_random_are_not() {
        let r = Radar { pri_us: vec![800.0], jitter: 0.08, rotation_s: 0.0, peak_db: 30.0, ..atc() };
        let c = heard(&r, 2.4e6, 0.0, 3.0, 4.0, 0.0, 5);
        let rep = report(&c, 1300e6).expect("a radar");
        assert!(rep.jittered && rep.steady, "{rep:?}");
        assert!((rep.prf_hz - 1250.0).abs() < 30.0, "{rep:?}");
        // the same number of pulses at random moments
        let mut rng = Rng(77);
        let mut t = 0.0;
        let mut pulses = Vec::new();
        while t < 3e6 {
            t += -800.0 * rng.uniform().max(1e-9).ln();
            pulses.push(Pulse { t_us: t, width_us: 1.0, level_db: 25.0 + 3.0 * rng.gauss() as f32 });
        }
        assert!(report(&Capture { pulses, seconds: 3.0, overflow: false }, 1300e6).is_none());
    }

    #[test]
    fn noise_and_a_steady_carrier_give_nothing() {
        let mut d = Detector::new(2.4e6);
        let mut rng = Rng(9);
        let noise: Vec<u8> = (0..2_400_000 * 2).map(|_| (4.0 * rng.gauss()).round().clamp(-127.0, 127.0) as i8 as u8).collect();
        d.push_cs8(&noise);
        let c = d.finish();
        assert!(report(&c, 2800e6).is_none(), "{} pulses", c.pulses.len());
        // a carrier switched on and off: two long pulses, none kept
        let mut d = Detector::new(2.4e6);
        let x: Vec<Complex32> = (0..2_400_000).map(|k| if (k / 600_000) % 2 == 0 { Complex32::new(60.0, 0.0) } else { Complex32::new(0.0, 0.0) } + Complex32::new(4.0 * rng.gauss() as f32, 4.0 * rng.gauss() as f32)).collect();
        d.push(&x);
        assert!(d.finish().pulses.is_empty());
    }

    #[test]
    fn a_capture_goes_through_bytes_unchanged() {
        let c = capture(&atc(), 8e6, 2.0, 6);
        assert!(c.pulses.len() > 100);
        let back = Capture::from_bytes(&c.to_bytes()).unwrap();
        assert_eq!(back.pulses, c.pulses);
        assert_eq!(back.seconds, c.seconds);
        // what the demo gets says the same as the detector would
        let rep = report(&capture(&atc(), 8e6, 11.0, 7), 2800e6).unwrap();
        assert_eq!(rep.kind, "surveillance", "{rep:?}");
    }
}
