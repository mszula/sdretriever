//! Listening to a DRM service (ETSI ES 201 980): the signal followed symbol by symbol for as long as it lasts, its main
//! service channel decoded (drm_msc.rs) and the service's audio frames taken out of it (drm_audio.rs). drm.rs finds the
//! signal and knows its frames.
//!
//! A signal on the short waves fades, comes over several paths at once and has other stations beside it. So the channel at
//! each cell is estimated from the pilots around it, in time and across carriers, each weighted by how much they have in
//! common with the cell when delays are within the guard interval and the fading isn't faster than the mode is made for
//! (Wiener interpolation). And each cell counts for as much as its carrier stands over the noise measured on it.

use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::dab_audio::{AudioStats, Codec};
use crate::drm::{
    AudioInfo, BANDWIDTH_HZ, Cell, Described, FS, Fac, Found, Mode, Multiplex, Rng, Service, ServiceParams, Spec, Station,
    Transmitter, band, bytes, decode_fac, decode_sdc, find_frames,
};
use crate::drm_audio::{Sound, TEXT, TextMessage};
use crate::drm_msc::{Deinterleaver, Msc, Soft};
use crate::filter::ComplexDecimator;
use crate::fm::Mixer;
use crate::narrow::Narrow;

/// What it takes to find the signal, seconds.
const LOOK_S: f64 = 1.6;
/// FAC blocks that may fail in a row before the signal is looked for again.
const LOST: u32 = 12;
/// Pilots an estimate is made of: in time, and across carriers.
const IN_TIME: usize = 6;
const ACROSS: usize = 12;
/// The fading that an estimate allows for, turns between two pilots on the same carrier.
const FADING: f64 = 0.08;
/// The noise of a pilot that it counts on, of the channel's power.
const PILOT_NOISE: f64 = 0.06;
/// Less than any noise: that of a carrier without cells.
const UNUSED: f32 = 1e-9;

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    /// The signal is found and its frames are followed.
    pub synced: bool,
    pub mode: Option<Mode>,
    pub bandwidth_hz: Option<u32>,
    pub msc: Option<&'static str>,
    pub long_interleaving: Option<bool>,
    /// Share of good FAC blocks over the last ones.
    pub fac_quality: f32,
    /// How far the cells of the audio lie from where they belong.
    pub mer_db: Option<f32>,
    /// The reference frequency against the one asked for.
    pub freq_offset_hz: f64,
    pub services: Vec<Service>,
    /// The service asked for, and whether the station has said how to decode it.
    pub service: Option<u32>,
    pub decoding: bool,
    pub codec: Option<Codec>,
    pub audio: AudioStats,
    /// The text message: what is on now, as the station puts it.
    pub text: Option<String>,
}

// ---------- the channel ----------

/// Weights that make the best of measurements at `from` for the value at `to`, when `alike` says how much two places have
/// in common and each measurement has some noise of its own.
fn weights(from: &[f64], to: f64, noise: f64, alike: &dyn Fn(f64) -> f64) -> Vec<f32> {
    let n = from.len();
    let mut a: Vec<Vec<f64>> = (0..n)
        .map(|i| (0..n).map(|j| alike(from[i] - from[j]) + if i == j { noise } else { 0.0 }).chain([alike(from[i] - to)]).collect())
        .collect();
    // symmetric and positive, so it needs no pivots
    for i in 0..n {
        let top = a[i].clone();
        for (j, row) in a.iter_mut().enumerate() {
            if j != i {
                let f = row[i] / top[i];
                for (v, t) in row.iter_mut().zip(&top).skip(i) {
                    *v -= f * t;
                }
            }
        }
    }
    (0..n).map(|i| (a[i][n] / a[i][i]) as f32).collect()
}

fn sinc(x: f64) -> f64 {
    let x = std::f64::consts::PI * x;
    if x.abs() < 1e-9 { 1.0 } else { x.sin() / x }
}

/// The channel at every carrier of a band.
struct Estimator {
    lo: i32,
    hi: i32,
    /// Carriers with gain references, and one over what each carries in each symbol of a frame.
    grid: Vec<i32>,
    known: Vec<Vec<Option<Complex32>>>,
    /// For a cell so many symbols after the last pilot on its carrier.
    in_time: Vec<Vec<f32>>,
    /// For each carrier: the first of the grid's carriers that count, and how much each does.
    across: Vec<(usize, Vec<f32>)>,
}

impl Estimator {
    fn new(sp: &Spec, (lo, hi): (i32, i32), pilot: &dyn Fn(usize, i32) -> Option<Complex32>) -> Estimator {
        let grid: Vec<i32> = (lo..=hi).filter(|k| (k - sp.k0).rem_euclid(sp.x) == 0 && !sp.unused.contains(k)).collect();
        let known = (0..sp.symbols).map(|s| grid.iter().map(|&k| pilot(s, k).map(|p| p.conj() / p.norm_sqr())).collect()).collect();
        let y = sp.y as f64;
        let before = IN_TIME as i32 / 2 - 1;
        let times: Vec<f64> = (-before..=IN_TIME as i32 / 2).map(|m| m as f64 * y).collect();
        let in_time = (0..sp.y).map(|o| weights(&times, o as f64, PILOT_NOISE, &|t| sinc(2.0 * FADING * t / y))).collect();
        // paths within half a guard interval before and after the middle
        let spread = sp.ng as f64 / sp.nu as f64;
        let n = ACROSS.min(grid.len());
        let across = (lo..=hi)
            .map(|k| {
                let i = grid.partition_point(|&g| g < k).saturating_sub(n / 2).min(grid.len() - n);
                let from: Vec<f64> = grid[i..i + n].iter().map(|&g| g as f64).collect();
                (i, weights(&from, k as f64, PILOT_NOISE, &|d| sinc(spread * d)))
            })
            .collect();
        Estimator { lo, hi, grid, known, in_time, across }
    }

    /// The channel in the middle one of three frames of symbols: at the grid's carriers, and at all of them.
    fn channel(&self, sp: &Spec, ys: &VecDeque<Vec<Complex32>>) -> (Vec<Vec<Complex32>>, Vec<Vec<Complex32>>) {
        let ns = sp.symbols;
        let before = IN_TIME as i32 / 2 - 1;
        let grid: Vec<Vec<Complex32>> = (0..ns)
            .map(|s| {
                self.grid
                    .iter()
                    .enumerate()
                    .map(|(i, &k)| {
                        let n = ((k - sp.k0) / sp.x).rem_euclid(sp.y);
                        let o = (s as i32 - n).rem_euclid(sp.y);
                        let bin = k.rem_euclid(sp.nu as i32) as usize;
                        self.in_time[o as usize]
                            .iter()
                            .enumerate()
                            .filter_map(|(m, w)| {
                                let j = (ns as i32 + s as i32 - o + (m as i32 - before) * sp.y) as usize;
                                self.known[j % ns][i].map(|p| ys[j][bin] * p * *w)
                            })
                            .sum()
                    })
                    .collect()
            })
            .collect();
        let all = grid
            .iter()
            .map(|h| self.across.iter().map(|(i, w)| h[*i..].iter().zip(w).map(|(h, w)| h * *w).sum()).collect())
            .collect();
        (grid, all)
    }

    /// How much later than the symbols are taken the signal comes, samples: by the turn of the channel from one of the
    /// grid's carriers to the next.
    fn late(&self, sp: &Spec, grid: &[Vec<Complex32>]) -> f64 {
        let turn: Complex32 = grid
            .iter()
            .flat_map(|h| h.windows(2).zip(self.grid.windows(2)))
            .filter(|(_, k)| k[1] - k[0] == sp.x)
            .map(|(h, _)| h[1] * h[0].conj())
            .sum();
        -(turn.arg() as f64) * sp.nu as f64 / (TAU * sp.x as f64)
    }
}

// ---------- following the symbols ----------

/// The signal's carriers, symbol after symbol, from the stream around it.
struct Track {
    mode: Mode,
    f_ref: f64,
    mid: f64,
    mixer: Mixer,
    band: ComplexDecimator,
    /// The band's samples from sample `gone` on.
    y: Vec<Complex32>,
    gone: usize,
    /// Where the useful part of the next symbol begins, for the middle of the signal's paths, and how much longer than it
    /// should be a sample is.
    at: f64,
    slow: f64,
    /// The turning still to be taken out, Hz, and where it was at sample `from`.
    hz: f64,
    phase: f64,
    from: f64,
    fft: Arc<dyn rustfft::Fft<f32>>,
    /// The last three frames' symbols, by carrier (k mod Nu).
    ys: VecDeque<Vec<Complex32>>,
}

impl Track {
    fn new(f: &Found) -> Track {
        let sp = f.mode.spec();
        let mid = 0.5 * (f.lo + f.hi);
        let taps = band(f.lo, f.hi);
        let late = (taps.len() - 1) / 2;
        Track {
            mode: f.mode,
            f_ref: f.f_ref,
            mid,
            mixer: Mixer::new(f.f_ref + mid, FS),
            band: ComplexDecimator::new(taps, 1),
            y: Vec::new(),
            gone: 0,
            // the timing found is that of the guard interval's repetition, where the paths overlap best
            at: (f.start + f.first * (sp.nu + sp.ng) + sp.ng + late) as f64,
            slow: 0.0,
            hz: f.cfo - mid,
            phase: 0.0,
            from: 0.0,
            fft: rustfft::FftPlanner::new().plan_fft_forward(sp.nu),
            ys: VecDeque::new(),
        }
    }

    fn push(&mut self, x: &[Complex32]) {
        let mut x = x.to_vec();
        self.mixer.process(&mut x);
        self.band.process(&x, &mut self.y);
    }

    /// The next symbol, when all of it came.
    fn symbol(&mut self) -> bool {
        let sp = self.mode.spec();
        let (nu, ng) = (sp.nu, sp.ng);
        // half a guard interval early, so that paths on both sides of the middle are whole
        let first = (self.at - 0.5 * ng as f64).round() as usize;
        if first + nu > self.gone + self.y.len() {
            return false;
        }
        let early = self.at - first as f64;
        let turn = |hz: f64, n: f64| Complex64::from_polar(1.0, -TAU * (hz * n / FS).fract());
        let mut w = turn(self.hz, first as f64 - self.from) * turn(1.0, self.phase * FS);
        let step = turn(self.hz, 1.0);
        let mut b: Vec<Complex32> = self.y[first - self.gone..first - self.gone + nu]
            .iter()
            .map(|v| {
                let r = v * Complex32::new(w.re as f32, w.im as f32);
                w *= step;
                r
            })
            .collect();
        self.fft.process(&mut b);
        for (i, v) in b.iter_mut().enumerate() {
            let k = if i > nu / 2 { i as f64 - nu as f64 } else { i as f64 };
            let t = TAU * (k * early / nu as f64).fract();
            *v *= Complex32::from_polar(1.0, t as f32);
        }
        self.ys.push_back(b);
        self.at += (nu + ng) as f64 * (1.0 + self.slow);
        let done = (first + nu).saturating_sub(self.gone + nu + ng);
        self.y.drain(..done);
        self.gone += done;
        true
    }

    /// Moves the symbols towards the middle of the paths, which come `late` samples after them, and learns from it how the
    /// radio's clock runs against the station's.
    fn settle(&mut self, late: f64) {
        let sp = self.mode.spec();
        let by = 0.3 * late;
        self.at += by;
        self.slow += 0.03 * late / (sp.symbols * (sp.nu + sp.ng)) as f64;
        // the symbols already here as if they had been taken so too
        let step = TAU * by / sp.nu as f64;
        let turns: Vec<Complex32> = (0..sp.nu)
            .map(|i| Complex32::from_polar(1.0, (step * if i > sp.nu / 2 { i as f64 - sp.nu as f64 } else { i as f64 }) as f32))
            .collect();
        for y in &mut self.ys {
            for (v, t) in y.iter_mut().zip(&turns) {
                *v *= t;
            }
        }
    }

    /// Turns by `hz` more from here on.
    fn retune(&mut self, hz: f64) {
        self.phase = (self.phase + self.hz * (self.at - self.from) / FS).fract();
        self.from = self.at;
        self.hz += hz;
    }

    /// How fast the continuous pilots of the last frame still turn, Hz; None when they are lost in noise.
    fn turning(&self) -> Option<f64> {
        let sp = self.mode.spec();
        let n = self.ys.len();
        let (mut sum, mut all) = (Complex32::default(), 0.0);
        for s in n - sp.symbols..n {
            for (k, _) in sp.freq {
                let (a, b) = (self.ys[s - 1][k as usize], self.ys[s][k as usize]);
                let d = b * a.conj() * if sp.flip.contains(&k) { -1.0 } else { 1.0 };
                sum += d;
                all += d.norm();
            }
        }
        (sum.norm() > 0.4 * all).then(|| sum.arg() as f64 / TAU * FS / (sp.nu + sp.ng) as f64)
    }
}

// ---------- the receiver ----------

/// What stays the same until the station changes its channel.
struct Channel {
    fac: Fac,
    estimator: Estimator,
    /// Cells of a multiplex frame.
    cells: usize,
    interleaving: Deinterleaver,
    /// Noise at each carrier.
    noise: Vec<f32>,
}

/// The service that plays.
struct Playing {
    multiplex: Multiplex,
    info: AudioInfo,
    msc: Msc,
    sound: Sound,
}

pub struct Receiver {
    narrow: Narrow,
    track: Option<Track>,
    /// For the FAC before the spectrum occupancy is known.
    core: Option<Estimator>,
    channel: Option<Channel>,
    /// A FAC block with other channel parameters than those in use.
    other: Option<Fac>,
    /// The frame's place in the super frame, and the cells of the audio since the super frame began, unless it was joined
    /// in the middle.
    place: usize,
    cells: Option<Vec<Soft>>,
    failed: u32,
    window: VecDeque<bool>,
    services: Vec<ServiceParams>,
    described: Described,
    want: Option<u32>,
    playing: Option<Playing>,
    text: TextMessage,
    mer: Option<f32>,
    out: Vec<Vec<u8>>,
}

impl Receiver {
    /// `offset_hz`: the station's reference frequency minus the tuned one.
    pub fn new(fs: f64, offset_hz: f64) -> Receiver {
        Receiver {
            narrow: Narrow::new(fs, offset_hz, FS as usize, 0.0),
            track: None,
            core: None,
            channel: None,
            other: None,
            place: 0,
            cells: None,
            failed: 0,
            window: VecDeque::new(),
            services: Vec::new(),
            described: Described::default(),
            want: None,
            playing: None,
            text: TextMessage::default(),
            mer: None,
            out: Vec::new(),
        }
    }

    /// The service to play, by its identifier.
    pub fn select(&mut self, id: Option<u32>) {
        if self.want != id {
            self.want = id;
            self.playing = None;
            self.text = TextMessage::default();
        }
    }

    pub fn push(&mut self, iq: &[Complex32]) {
        self.narrow.push(iq);
        if self.track.is_none() {
            let need = (LOOK_S * FS) as usize;
            while self.narrow.stream.len() >= need {
                if let Some(f) = find_frames(&self.narrow.stream[..need]) {
                    self.begin(&f);
                    break;
                }
                let next = self.narrow.gone + (need / 2) as u64;
                self.narrow.drop_before(next);
            }
        }
        let Some(track) = &mut self.track else { return };
        track.push(&self.narrow.stream);
        let all = self.narrow.all();
        self.narrow.drop_before(all);
        while self.track.as_mut().is_some_and(|t| t.symbol()) {
            self.symbol();
        }
    }

    /// Encoded audio frames since the last call (an empty one: lost, play silence for it).
    pub fn take_frames(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.out)
    }

    pub fn status(&self) -> Status {
        let fac = self.channel.as_ref().map(|c| c.fac);
        let good = self.window.iter().filter(|&&g| g).count();
        Status {
            synced: self.track.is_some(),
            mode: self.track.as_ref().map(|t| t.mode),
            bandwidth_hz: fac.map(|f| BANDWIDTH_HZ[f.occupancy as usize]),
            msc: fac.map(|f| if f.msc_mode == 3 { "16-QAM" } else { "64-QAM" }),
            long_interleaving: fac.map(|f| !f.short_interleaving),
            fac_quality: good as f32 / self.window.len().max(1) as f32,
            mer_db: self.mer,
            freq_offset_hz: self.track.as_ref().map_or(0.0, |t| t.f_ref + t.hz + t.mid),
            services: self.services.iter().map(|p| self.described.service(p)).collect(),
            service: self.want,
            decoding: self.playing.is_some(),
            codec: self.playing.as_ref().map(|p| p.sound.codec().clone()),
            audio: self.playing.as_ref().map_or_else(AudioStats::default, |p| p.sound.stats()),
            text: self.text.text.clone(),
        }
    }

    fn begin(&mut self, f: &Found) {
        let sp = f.mode.spec();
        self.core = Some(Estimator::new(sp, sp.core(), &|s, k| sp.core_pilot(s, k)));
        if self.track.as_ref().is_some_and(|t| t.mode != f.mode) {
            self.channel = None;
        }
        self.track = Some(Track::new(f));
        self.failed = 0;
        self.cells = None;
    }

    /// After each symbol: at the end of a frame, the one before it is read, with pilots on both sides.
    fn symbol(&mut self) {
        let Some(track) = &mut self.track else { return };
        let n = track.mode.spec().symbols;
        if track.ys.len() < 2 * n || !track.ys.len().is_multiple_of(n) {
            return;
        }
        if let Some(hz) = track.turning() {
            track.retune(0.3 * hz);
        }
        if track.ys.len() < 3 * n {
            return;
        }
        self.frame();
        if self.failed >= LOST {
            self.track = None;
        }
        if let Some(track) = &mut self.track {
            track.ys.drain(..n);
        }
    }

    fn frame(&mut self) {
        let Some(track) = &mut self.track else { return };
        let sp = track.mode.spec();
        // the channel by all the pilots there are, or by those that every occupancy has
        let estimator = match (&self.channel, &self.core) {
            (Some(c), _) => &c.estimator,
            (None, Some(e)) => e,
            _ => return,
        };
        let (grid, h) = estimator.channel(sp, &track.ys);
        let late = estimator.late(sp, &grid);
        let ys = &track.ys;
        let (lo, hi) = (estimator.lo, estimator.hi);
        let noise = self.channel.as_ref().map_or_else(|| vec![1.0; (hi - lo + 1) as usize], |c| c.noise.clone());
        // a cell on its channel's scale, and that channel's power over the noise on the carrier
        let cell = |s: usize, k: i32| -> Soft {
            let i = (k - lo) as usize;
            let (y, h) = (ys[sp.symbols + s][k.rem_euclid(sp.nu as i32) as usize], h[s][i]);
            let p = h.norm_sqr();
            if p > 0.0 { (y * h.conj() / p, p / noise[i]) } else { (y, 0.0) }
        };
        let fac_cells: Vec<Soft> = sp.fac_cells().iter().map(|&(s, k)| cell(s, k)).collect();
        let fac = decode_fac(&fac_cells);
        let expected = (self.place + 1) % 3;
        self.place = expected;
        self.window.push_back(fac.is_some());
        if self.window.len() > 25 {
            self.window.pop_front();
        }
        self.failed = if fac.is_some() { 0 } else { self.failed + 1 };
        // an 8-bit CRC lets one noise in 256 through, so only a second block like it changes the channel
        let changed = fac.filter(|f| self.channel.as_ref().is_none_or(|c| c.fac.key() != f.key()));
        if let Some(f) = changed {
            if self.channel.is_none() || self.other.is_some_and(|o| o.key() == f.key()) {
                self.channel = Channel::new(sp, f);
                self.cells = None;
                self.other = None;
                self.place = f.place();
                self.services.clear();
                self.described = Described::default();
                self.playing = None;
            } else {
                self.other = Some(f);
            }
            track.settle(late);
            return;
        }
        let Some(channel) = &mut self.channel else { return track.settle(late) };
        if let Some(f) = fac {
            self.other = None;
            self.place = f.place();
            match self.services.iter_mut().find(|s| s.short_id == f.service.short_id) {
                Some(s) => *s = f.service,
                None => self.services.push(f.service),
            }
            self.services.sort_by_key(|s| s.short_id);
        }
        if self.place != expected && self.cells.is_some() {
            self.cells = None;
            channel.interleaving.clear();
        }
        // how far every cell lies from where it belongs, against the noise on its carrier: by symbol, because a crack of
        // static or a gap in the stream spoils a few of them, and then by carrier, because of what is beside the signal
        let occupancy = channel.fac.occupancy as usize;
        let sixteen = channel.fac.msc_mode == 3;
        let kinds: Vec<Vec<Cell>> = (0..sp.symbols).map(|s| (lo..=hi).map(|k| sp.cell(occupancy, self.place, s, k)).collect()).collect();
        let cells: Vec<Vec<Soft>> = (0..sp.symbols).map(|s| (lo..=hi).map(|k| cell(s, k)).collect()).collect();
        let off = |s: usize, i: usize| -> Option<f32> {
            let sent = match kinds[s][i] {
                Cell::Off => return None,
                Cell::Pilot(p) => p,
                Cell::Fac => nearest(cells[s][i].0, 2),
                Cell::Sdc => nearest(cells[s][i].0, if channel.fac.sdc_mode == 0 { 4 } else { 2 }),
                Cell::Msc => nearest(cells[s][i].0, if sixteen { 4 } else { 8 }),
            };
            Some((cells[s][i].0 - sent).norm_sqr() * cells[s][i].1)
        };
        let mean = |v: &mut dyn Iterator<Item = f32>| {
            let (sum, n) = v.fold((0f32, 0f32), |a, v| (a.0 + v, a.1 + 1.0));
            (sum / n.max(1.0)).max(UNUSED)
        };
        let by_symbol: Vec<f32> = (0..sp.symbols).map(|s| mean(&mut (0..noise.len()).filter_map(|i| off(s, i)))).collect();
        let by_carrier: Vec<f32> = (0..noise.len())
            .map(|i| mean(&mut (0..sp.symbols).filter_map(|s| off(s, i).map(|v| v / by_symbol[s]))))
            .collect();
        let worth = |s: usize, i: usize| (cells[s][i].0, cells[s][i].1 / by_symbol[s]);
        channel.measure(&by_carrier);
        if self.place == 0 {
            let sdc: Vec<Soft> = sp.sdc_cells(occupancy).iter().map(|&(s, k)| worth(s, (k - lo) as usize)).collect();
            if let Some(data) = decode_sdc(&sdc, channel.fac.sdc_mode == 0) {
                self.described.update(Described::read(&data));
            }
            self.cells = Some(Vec::new());
        }
        let msc = (0..sp.symbols).flat_map(|s| (0..noise.len()).map(move |i| (s, i))).filter(|&(s, i)| kinds[s][i] == Cell::Msc);
        let msc: Vec<Soft> = msc.map(|(s, i)| worth(s, i)).collect();
        self.mer = Some(10.0 * mean(&mut msc.iter().map(|c| c.1)).log10());
        if let Some(cells) = &mut self.cells {
            cells.extend(msc);
        }
        track.settle(late);
        while let Some(cells) = &mut self.cells
            && cells.len() >= channel.cells
        {
            let rest = cells.split_off(channel.cells);
            let frame = std::mem::replace(cells, rest);
            if self.place == 2 && cells.len() < channel.cells {
                self.cells = None;
            }
            if let Some(frame) = channel.interleaving.push(frame) {
                Playing::follow(&mut self.playing, self.want, &self.services, &self.described, channel);
                if let Some(p) = &mut self.playing {
                    self.out.extend(p.decode(&frame, &mut self.text));
                }
            }
        }
    }
}

impl Channel {
    fn new(sp: &Spec, fac: Fac) -> Option<Channel> {
        let occupancy = fac.occupancy as usize;
        let band = sp.band[occupancy]?;
        let estimator = Estimator::new(sp, band, &|s, k| sp.pilot(s, k, sp.boost[occupancy]));
        // three multiplex frames fill a super frame but for the last cell or two
        let cells = sp.msc_cells(occupancy) / 3;
        let interleaving = Deinterleaver::new(cells, !fac.short_interleaving);
        Some(Channel { fac, estimator, cells, interleaving, noise: vec![1.0; (band.1 - band.0 + 1) as usize] })
    }

    /// Takes in the noise measured on each carrier in a frame, against what it was thought to be.
    fn measure(&mut self, times: &[f32]) {
        let n = times.len();
        // a carrier has a dozen cells or so, so its neighbours help; one that is never used has nothing to say
        let now: Vec<f32> = times.iter().zip(&self.noise).map(|(t, v)| t * v).collect();
        for i in 0..n {
            let near = || (i.saturating_sub(1)..(i + 2).min(n)).filter(|&j| times[j] > UNUSED).map(|j| now[j]);
            let mean = near().sum::<f32>() / near().count().max(1) as f32;
            self.noise[i] = 0.8 * self.noise[i] + 0.2 * mean.max(0.05);
        }
        // only what carriers are to one another counts here; the level goes by symbol
        let mean = self.noise.iter().sum::<f32>() / n as f32;
        self.noise.iter_mut().for_each(|v| *v /= mean);
    }
}

/// The nearest point of a square constellation with so many levels on each axis and a mean power of one.
fn nearest(z: Complex32, levels: u8) -> Complex32 {
    let most = levels as f32 - 1.0;
    let unit = (2.0 * (most * (most + 2.0)) / 3.0).sqrt();
    let level = |v: f32| (((v * unit + most) * 0.5).round() * 2.0 - most).clamp(-most, most) / unit;
    Complex32::new(level(z.re), level(z.im))
}

impl Playing {
    /// Sets up what the wanted service needs, once the station has described it, and again when it says otherwise.
    fn follow(
        playing: &mut Option<Playing>,
        want: Option<u32>,
        services: &[ServiceParams],
        described: &Described,
        channel: &Channel,
    ) {
        let found = want.and_then(|id| services.iter().find(|s| s.id == id)).filter(|s| !s.data && !s.audio_ca).and_then(|s| {
            let info = described.audio[s.short_id as usize].as_ref()?;
            Some((info, described.multiplex.as_ref()?))
        });
        let Some((info, multiplex)) = found else {
            *playing = None;
            return;
        };
        if playing.as_ref().is_some_and(|p| p.info == *info && p.multiplex == *multiplex) {
            return;
        }
        *playing = Playing::new(info, multiplex, channel);
    }

    fn new(info: &AudioInfo, multiplex: &Multiplex, channel: &Channel) -> Option<Playing> {
        let sixteen = match channel.fac.msc_mode {
            0 => false,
            3 => true,
            _ => return None,
        };
        let strong = multiplex.streams.iter().map(|s| s.0).sum::<usize>();
        let all = strong + multiplex.streams.iter().map(|s| s.1).sum::<usize>();
        let msc = Msc::new(channel.cells, sixteen, multiplex.protection, strong)?;
        if 8 * all > msc.bits() || info.stream as usize >= multiplex.streams.len() {
            return None;
        }
        Some(Playing { multiplex: multiplex.clone(), info: info.clone(), msc, sound: Sound::new(info)? })
    }

    /// The audio frames of a multiplex frame.
    fn decode(&mut self, cells: &[Soft], text: &mut TextMessage) -> Vec<Vec<u8>> {
        let all = bytes(&self.msc.decode(cells));
        // part A of every stream, then part B of every stream
        let streams = &self.multiplex.streams;
        let i = self.info.stream as usize;
        let (a, b) = streams[i];
        let at_a: usize = streams[..i].iter().map(|s| s.0).sum();
        let at_b: usize = streams.iter().map(|s| s.0).sum::<usize>() + streams[..i].iter().map(|s| s.1).sum::<usize>();
        let mut frame = [&all[at_a..at_a + a], &all[at_b..at_b + b]].concat();
        if self.info.text && frame.len() >= TEXT {
            let end = frame.split_off(frame.len() - TEXT);
            text.push(&end);
        }
        self.sound.push(&frame, a)
    }
}

/// A station on the air as an endless cs8 stream, for the demo: its reference frequency `offset_hz` from the centre.
pub struct DemoStream {
    tx: Transmitter,
    fs: f64,
    /// The station at 48 kHz from sample `gone` on, and how many samples at `fs` were given.
    base: Vec<Complex32>,
    gone: usize,
    given: u64,
    up: Mixer,
    noise: Rng,
}

impl DemoStream {
    pub fn new(station: Station, fs: f64, offset_hz: f64, seed: u64) -> DemoStream {
        let tx = Transmitter::new(station, seed);
        DemoStream { tx, fs, base: Vec::new(), gone: 0, given: 0, up: Mixer::new(-offset_hz, fs), noise: Rng(seed | 1) }
    }

    /// The next `n` samples.
    pub fn next(&mut self, n: usize) -> Vec<u8> {
        let mut x = Vec::with_capacity(n);
        for i in 0..n as u64 {
            let at = (self.given + i) as f64 * FS / self.fs;
            let first = at as usize;
            while self.gone + self.base.len() < first + 4 {
                self.base.extend(self.tx.symbol());
            }
            // a curve through four samples: the station's images are far below the noise
            let p = &self.base[first - self.gone..];
            let t = (at - first as f64) as f32;
            let c = [(1.0 - t) * (2.0 - t) * t / -6.0, (2.0 - t) * (1.0 - t * t) / 2.0, (2.0 - t) * (1.0 + t) * t / 2.0, (t * t - 1.0) * t / 6.0];
            x.push(p.iter().zip(c).map(|(p, c)| p * c).sum::<Complex32>() * 14.0);
        }
        self.given += n as u64;
        let done = (self.given as f64 * FS / self.fs) as usize - self.gone;
        self.base.drain(..done);
        self.gone += done;
        self.up.process(&mut x);
        let mut step = |v: f32| {
            let noise = (0..6).map(|_| self.noise.bit() as f32).sum::<f32>() - 3.0;
            (v + noise).round().clamp(-127.0, 127.0) as i8 as u8
        };
        x.iter().flat_map(|v| [step(v.re), step(v.im)]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drm::tests::{air, station};
    use crate::drm::{SynthService, Stream};
    use crate::drm_aac::stream;
    use crate::drm_aac::tests::{clip, heard};
    use crate::drm_audio::tests::{frames, plain_usac, super_frames};

    /// What comes out of the receiver, given the signal as a radio does, piece by piece.
    fn listen(x: &[Complex32], id: u32) -> (Vec<Vec<u8>>, Status) {
        let mut rx = Receiver::new(FS, 0.0);
        rx.select(Some(id));
        let mut out = Vec::new();
        for piece in x.chunks(4_800) {
            rx.push(piece);
            out.extend(rx.take_frames());
        }
        (out, rx.status())
    }

    /// Where the frames that came first are in what was sent, and that all the others follow on them.
    fn follows(out: &[Vec<u8>], sent: &[Vec<u8>]) -> usize {
        let at = (0..sent.len()).find(|&i| (0..5).all(|k| out[k] == sent[(i + k) % sent.len()])).expect("frames that were sent");
        for (i, f) in out.iter().enumerate() {
            assert_eq!(f, &sent[(at + i) % sent.len()], "frame {i} of {}", out.len());
        }
        at
    }

    #[test]
    fn plays_a_station_in_every_mode_through_an_echo_drift_and_noise() {
        // mode, occupancy, 16-QAM, short interleaving, protection, bytes of a multiplex frame and those of them with the
        // higher protection, SNR; the last as an older station that guards the beginning of each frame better
        let cases = [
            (Mode::A, 3, true, false, (0, 1), 900, 0, 18.0),
            (Mode::B, 3, false, false, (0, 0), 850, 0, 21.0),
            (Mode::C, 5, false, true, (0, 1), 1_300, 0, 24.0),
            (Mode::D, 5, false, false, (0, 0), 900, 0, 22.0),
            (Mode::B, 5, false, true, (0, 2), 1_200, 14 + 10 * 31, 26.0),
        ];
        for (i, &(mode, occupancy, msc_16qam, short_interleaving, protection, len, strong, snr)) in cases.iter().enumerate() {
            let mut st = Station { msc_16qam, short_interleaving, protection, ..station(mode, occupancy, false) };
            st.services[0].stream = stream(&clip(), len, strong, "Made-up words on a programme");
            let x = air(&st.baseband(14.0, 20, 5 + i as u64), 700.0, 15.0, (24, 0.4), snr, 40 + i as u64);
            let (out, status) = listen(&x, 0x4A_1234);
            assert_eq!(status.audio.lost, 0, "case {i}: {status:?}");
            // 14 s but for finding the signal, the super frame it began in and the interleaving
            assert!(out.len() >= 230, "case {i}: {}", out.len());
            follows(&out, &heard());
            assert_eq!(status.text.as_deref(), Some("Made-up words on a programme"), "case {i}");
            assert_eq!(status.codec.as_ref().map(|c| (c.name.as_str(), c.sample_rate, c.channels)), Some(("AAC", 24_000, 1)));
            assert!((status.freq_offset_hz - 700.0).abs() < 1.0, "case {i}: {}", status.freq_offset_hz);
            assert_eq!((status.mode, status.long_interleaving), (Some(mode), Some(!short_interleaving)));
        }
    }

    #[test]
    fn plays_the_second_service_in_xhe_aac() {
        let mut r = Rng(0x1357_9BDF);
        let sent = frames(200, 396, &mut r);
        let all: Vec<Vec<u8>> = super_frames(&sent, 396).into_iter().map(|f| [&f[..], &[0; 4]].concat()).collect();
        let mut st = station(Mode::B, 3, false);
        st.services[0].stream = stream(&clip()[..100], 824, 0, "x").map(|s| Stream { frames: s.frames.iter().map(|f| f[..400].to_vec()).collect(), ..s });
        st.services[1] = SynthService { id: 0x4A_1235, label: "Fictive Two", audio: true, stream: Some(Stream { info: plain_usac(), strong: 0, frames: all }), ..Default::default() };
        let x = air(&st.baseband(9.0, 0, 3), -200.0, -10.0, (30, 0.3), 21.0, 8);
        let (out, status) = listen(&x, 0x4A_1235);
        assert_eq!(status.codec.map(|c| c.name), Some("xHE-AAC".into()));
        let first = out.iter().position(|f| !f.is_empty()).unwrap();
        // up to where the made-up stream begins again
        let whole = out[first..].iter().take_while(|f| !f.is_empty()).count();
        assert!(whole > 40, "{whole} of {}", out.len());
        follows(&out[first..first + whole], &sent);
    }

    #[test]
    fn a_gap_is_silence_and_the_sound_goes_on() {
        let mut st = station(Mode::B, 3, false);
        st.short_interleaving = true;
        st.services[0].stream = stream(&clip(), 850, 0, "x");
        let mut x = air(&st.baseband(14.0, 0, 9), 50.0, 5.0, (0, 0.0), 24.0, 2);
        let noise = air(&vec![Complex32::new(1.0, 0.0); x.len()], 0.0, 0.0, (0, 0.0), -20.0, 3);
        for i in (6.0 * FS) as usize..(7.0 * FS) as usize {
            x[i] = noise[i] * 0.1;
        }
        let (out, status) = listen(&x, 0x4A_1234);
        let gone = out.iter().filter(|f| f.is_empty()).count();
        assert!((20..=50).contains(&gone), "{gone}: {status:?}");
        let sent = heard();
        let first = follows(&out[..50], &sent);
        // after it the frames are where they would have been without it
        let last = out.len() - 20;
        assert_eq!(out[last], sent[(first + last) % sent.len()]);
        assert!(out.iter().all(|f| f.is_empty() || sent.contains(f)));
    }

    #[test]
    fn noise_and_a_carrier_give_no_sound() {
        let carrier = air(&vec![Complex32::new(1.0, 0.0); 6 * FS as usize], 400.0, 0.0, (0, 0.0), -3.0, 77);
        let (out, status) = listen(&carrier, 1);
        assert!(out.is_empty() && !status.decoding && status.services.is_empty(), "{status:?}");
        // a station that is there, but not the service asked for
        let mut st = station(Mode::B, 3, false);
        st.services[0].stream = stream(&clip(), 850, 0, "x");
        let (out, status) = listen(&st.baseband(4.0, 0, 1), 0x12_3456);
        assert!(out.is_empty() && !status.decoding);
        assert_eq!(status.services[0].label.as_deref(), Some("Fictive Radio"));
    }

    #[test]
    fn the_demo_s_station_plays_from_a_radio_s_stream() {
        let fs = 912_000.0;
        let mut tx = DemoStream::new(crate::drm::demo(stream(&clip(), 850, 0, "Demo")), fs, 150e3, 3);
        let mut rx = Receiver::new(fs, 150e3);
        rx.select(Some(0xD0_0001));
        let mut out = Vec::new();
        for _ in 0..80 {
            rx.push(&crate::filter::cs8_to_complex(&tx.next(91_200)));
            out.extend(rx.take_frames());
        }
        let status = rx.status();
        assert!(out.len() > 80 && status.audio.lost == 0, "{} {status:?}", out.len());
        assert!(status.mer_db.unwrap() > 22.0, "{status:?}");
        follows(&out, &heard());
    }
}
