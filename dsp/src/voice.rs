//! Digital voice besides DMR: D-STAR (dstar.rs), Yaesu System Fusion (ysf.rs) and M17 (m17.rs), which radio amateurs
//! use, P25 Phase 1 (p25.rs), used by emergency services and others in North America, Australia and elsewhere, and
//! NXDN (nxdn.rs) and dPMR (dpmr.rs), the narrow modes of businesses. What comes out is who talks to whom, and from
//! the amateurs' modes also the text a radio sends along to everybody and where it says it is. Voice is never decoded,
//! nor is anything encrypted, nor a text that goes with a call to one person.
//!
//! Most of them send 4800 symbols a second in a 12.5 kHz channel, so one FM receiver feeds their decoders, and each
//! looks for its own frames. dPMR and the slower NXDN send 2400 in 6.25 kHz: a second receiver with a narrower filter
//! takes the first one's samples. A mode counts only when its own check passed (D-STAR: the header's CRC; YSF: the
//! FICH's Golay code and CRC; P25: the NID's BCH code; M17: the link setup's CRC, or voice frames whose Golay words count
//! in order; NXDN and dPMR: a message's CRC, or several short ones that agree), never because of a sync pattern alone.
//!
//! This file has what they share: the matched filter with the search for a sync pattern, the Viterbi decoder, the
//! Golay code, the list of calls and the synthetic signals.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::receiver::{Mode, Receiver, Squelch};
use crate::{dpmr, dstar, m17, nxdn, p25, ysf};

pub const SYMBOL_RATE: f64 = 4800.0;
/// Silence after which the same people talking again is another call.
const CALL_GAP_S: f64 = 10.0;
/// The filter for 6.25 kHz channels: they are 4 to 5 kHz wide, and the tuning may be a little off.
const NARROW_HZ: f64 = 7_000.0;

// ---------- what was heard ----------

/// A call heard: who to whom, from the first to the last sign of it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Call {
    /// "D-STAR", "YSF", "P25", "NXDN", "dPMR" or "M17"
    pub mode: &'static str,
    /// Call sign (D-STAR with its suffix, as in "N0CALL/ABCD") or the radio's number (P25, NXDN, dPMR).
    pub from: Option<String>,
    /// Call sign, "CQCQCQ" or "ALL" for everybody, a D-STAR gateway command, or the number of a talkgroup or a radio.
    /// dPMR writes a talkgroup with asterisks for the digits that may be any.
    pub to: Option<String>,
    /// Repeaters, reflectors or gateways named on air.
    pub via: Vec<String>,
    pub group: Option<bool>,
    /// Only P25, NXDN and M17 say; the others have no such field.
    pub encrypted: Option<bool>,
    pub emergency: bool,
    /// What the radio wrote to everybody along with the voice (D-STAR, M17).
    pub text: Option<String>,
    /// Where it last said it is, degrees (D-STAR, YSF, M17).
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub first_s: f64,
    pub last_s: f64,
    /// The end of the transmission was heard.
    pub ended: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// Frames of all modes that passed a check, and D-STAR's data syncs after a header that did.
    pub frames: u32,
    /// The one with the most frames first.
    pub modes: Vec<&'static str>,
    #[serde(skip)]
    per_mode: Vec<(&'static str, u32)>,
    /// P25 network access codes, most common first.
    pub nacs: Vec<u16>,
    /// NXDN radio access numbers, most common first. 0 is the one that every radio lets through.
    pub rans: Vec<u8>,
    /// dPMR colour codes (0 to 63), most common first.
    pub colours: Vec<u8>,
    pub calls: Vec<Call>,
    pub seconds: f64,
    /// Each mode's symbols, in levels (±1, ±3), from the frames that passed their check.
    #[serde(skip)]
    levels: Vec<(&'static str, Vec<f32>)>,
}

/// Symbols kept of each mode for its picture.
const MOST_LEVELS: usize = 20_000;

/// What one frame says, in the terms the modes share.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sign {
    pub mode: &'static str,
    /// The frame's start and end, seconds into the stream.
    pub first_s: f64,
    pub last_s: f64,
    /// Somebody talking, and not a control channel for example.
    pub call: bool,
    pub from: Option<String>,
    pub to: Option<String>,
    pub via: Vec<String>,
    pub group: Option<bool>,
    pub encrypted: Option<bool>,
    pub emergency: bool,
    pub text: Option<String>,
    pub place: Option<(f64, f64)>,
    pub end: bool,
}

impl Summary {
    /// A frame, with its symbols in levels.
    pub(crate) fn heard(&mut self, s: Sign, levels: &[f32]) {
        let kept = match self.levels.iter_mut().find(|(m, _)| *m == s.mode) {
            Some((_, v)) => v,
            None => {
                self.levels.push((s.mode, Vec::new()));
                &mut self.levels.last_mut().unwrap().1
            }
        };
        kept.extend_from_slice(levels);
        if kept.len() > MOST_LEVELS {
            kept.drain(..kept.len() - MOST_LEVELS);
        }
        self.add(s);
    }

    /// The four levels of the mode heard most (D-STAR's GMSK has none).
    pub fn constellation(&self) -> Option<crate::constellation::Constellation> {
        let (mode, v) = self.modes.iter().find_map(|m| self.levels.iter().find(|(l, v)| l == m && !v.is_empty()))?;
        let modulation = if [p25::MODE, ysf::MODE].contains(mode) { "c4fm" } else { "fsk4" };
        crate::constellation::fsk(modulation, v, 4)
    }

    pub(crate) fn add(&mut self, s: Sign) {
        self.frames += 1;
        match self.per_mode.iter_mut().find(|(m, _)| *m == s.mode) {
            Some(m) => m.1 += 1,
            None => self.per_mode.push((s.mode, 1)),
        }
        self.per_mode.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
        self.modes = self.per_mode.iter().map(|&(m, _)| m).collect();
        if !s.call {
            return;
        }
        // frames repeat the names, or carry only some of them: whatever does not contradict the last call belongs to it
        let agrees = |a: &Option<String>, b: &Option<String>| a.is_none() || b.is_none() || a == b;
        let last = self.calls.iter_mut().rev().find(|c| c.mode == s.mode);
        let after = match last.filter(|c| !c.ended && s.first_s - c.last_s < CALL_GAP_S && agrees(&c.from, &s.from) && agrees(&c.to, &s.to)) {
            Some(c) => {
                c.from = c.from.take().or(s.from);
                c.to = c.to.take().or(s.to);
                c.group = c.group.or(s.group);
                c.encrypted = s.encrypted.or(c.encrypted);
                c.emergency |= s.emergency;
                c.text = s.text.or(c.text.take());
                if let Some((lat, lon)) = s.place {
                    (c.lat, c.lon) = (Some(lat), Some(lon));
                }
                c.ended |= s.end;
                c.last_s = c.last_s.max(s.last_s);
                for v in s.via {
                    if !c.via.contains(&v) {
                        c.via.push(v);
                    }
                }
                Some(c)
            }
            // an end alone (P25 repeaters send them while nobody talks) is not a call
            None if s.end && s.from.is_none() && s.to.is_none() => None,
            None => {
                self.calls.push(Call {
                    mode: s.mode,
                    from: s.from,
                    to: s.to,
                    via: s.via,
                    group: s.group,
                    encrypted: s.encrypted,
                    emergency: s.emergency,
                    text: s.text,
                    lat: s.place.map(|p| p.0),
                    lon: s.place.map(|p| p.1),
                    first_s: s.first_s,
                    last_s: s.last_s,
                    ended: s.end,
                });
                self.calls.last_mut()
            }
        };
        // who is called may come after the text: one that goes to a single station is not for everybody
        if let Some(c) = after.filter(|c| c.group == Some(false)) {
            c.text = None;
        }
    }
}

/// How often each value came.
#[derive(Default)]
struct Counts<T>(Vec<(T, u32)>);

impl<T: Copy + PartialEq> Counts<T> {
    fn add(&mut self, v: T) {
        match self.0.iter_mut().find(|(n, _)| *n == v) {
            Some((_, count)) => *count += 1,
            None => self.0.push((v, 1)),
        }
    }

    /// The most common first.
    fn ranked(&mut self) -> Vec<T> {
        self.0.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
        self.0.iter().map(|&(v, _)| v).collect()
    }
}

/// An FM receiver for a 6.25 kHz channel in the middle of the samples that the wider one has at 48 kHz. So little is
/// left of the band that a quarter of that rate is enough, for the demodulator and for 2400 symbols a second.
struct Narrow {
    channel: ComplexDecimator,
    rate: f64,
    prev: Complex32,
    scale: f32,
    buf: Vec<Complex32>,
}

impl Narrow {
    fn new(if_rate: f64) -> Self {
        let rate = if_rate / 4.0;
        // ±1 is as far as the frequency may swing, a little more than the outer symbols with a tuning error
        let scale = (rate / (2.0 * std::f64::consts::PI * 0.4 * NARROW_HZ)) as f32;
        let channel = ComplexDecimator::new(lowpass(127, NARROW_HZ / 2.0, if_rate), 4);
        Self { channel, rate, prev: Complex32::new(1.0, 0.0), scale, buf: Vec::new() }
    }

    fn process(&mut self, x: &[Complex32]) -> Vec<f32> {
        self.buf.clear();
        self.channel.process(x, &mut self.buf);
        self.buf.iter().map(|&v| ((v * std::mem::replace(&mut self.prev, v).conj()).arg() * self.scale).clamp(-1.0, 1.0)).collect()
    }
}

/// The whole chain: IQ around a channel in, calls out.
pub struct Listener {
    /// The 12.5 kHz channel, and the 6.25 kHz one in the middle of it.
    rx: Receiver,
    narrow: Narrow,
    dstar: dstar::Decoder,
    ysf: ysf::Decoder,
    p25: p25::Decoder,
    m17: m17::Decoder,
    nxdn96: nxdn::Decoder,
    nxdn48: nxdn::Decoder,
    dpmr: dpmr::Decoder,
    fs: f64,
    samples: u64,
    nacs: Counts<u16>,
    rans: Counts<u8>,
    colours: Counts<u8>,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        let rx = Receiver::new(fs, offset_hz, Mode::Nfm, 12_500.0, Squelch::Off);
        let rate = rx.audio_rate;
        let narrow = Narrow::new(rx.if_rate);
        Self {
            rx,
            dstar: dstar::Decoder::new(rate),
            ysf: ysf::Decoder::new(rate),
            p25: p25::Decoder::new(rate),
            m17: m17::Decoder::new(rate),
            nxdn96: nxdn::Decoder::new(rate, nxdn::FAST),
            nxdn48: nxdn::Decoder::new(narrow.rate, nxdn::SLOW),
            dpmr: dpmr::Decoder::new(narrow.rate),
            narrow,
            fs,
            samples: 0,
            nacs: Counts::default(),
            rans: Counts::default(),
            colours: Counts::default(),
            summary: Summary::default(),
        }
    }

    /// Returns how many frames this piece added.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let before = self.summary.frames;
        let audio = self.rx.process(iq);
        for f in self.dstar.push(&audio) {
            self.summary.add(f.sign());
        }
        for f in self.ysf.push(&audio) {
            self.summary.heard(f.sign(), &f.levels);
        }
        for f in self.p25.push(&audio) {
            self.nacs.add(f.nac);
            self.summary.heard(f.sign(), &f.levels);
        }
        for f in self.m17.push(&audio) {
            self.summary.heard(f.sign(), &f.levels);
        }
        let narrow = self.narrow.process(self.rx.if_samples());
        for f in self.nxdn96.push(&audio).into_iter().chain(self.nxdn48.push(&narrow)) {
            if let Some(ran) = f.ran {
                self.rans.add(ran);
            }
            self.summary.heard(f.sign(), &f.levels);
        }
        for f in self.dpmr.push(&narrow) {
            if let Some(colour) = f.colour {
                self.colours.add(colour);
            }
            self.summary.heard(f.sign(), &f.levels);
        }
        self.summary.nacs = self.nacs.ranked();
        self.summary.rans = self.rans.ranked();
        self.summary.colours = self.colours.ranked();
        self.summary.seconds = self.seconds();
        (self.summary.frames - before) as usize
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }
}

/// One capture: a channel `offset_hz` from the centre of `iq`. None when no frame passed its check.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Summary> {
    let mut l = Listener::new(fs, offset_hz);
    for chunk in iq.chunks(1 << 18) {
        l.push(chunk);
    }
    (l.summary.frames > 0).then_some(l.summary)
}

/// A call sign or name as sent, in ASCII padded with spaces: None when empty or when it has anything unprintable.
pub(crate) fn name(b: &[u8]) -> Option<String> {
    if !b.iter().all(|c| (0x20..0x7F).contains(c)) {
        return None;
    }
    let s = b.iter().map(|&c| c as char).collect::<String>();
    // a module letter stands in the last place, after a varying number of spaces
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

/// What a transmission repeats about itself. A short CRC lets a wrong one through now and then, which would look like
/// another call, so one that was read with difficulty counts only when it comes twice.
pub(crate) struct Steady<T> {
    said: Option<T>,
    doubt: Option<T>,
}

impl<T: Copy + PartialEq> Steady<T> {
    pub fn new() -> Self {
        Self { said: None, doubt: None }
    }

    /// The same back, when it can be relied on.
    pub fn hear(&mut self, v: T, sure: bool) -> Option<T> {
        if sure || self.said == Some(v) || self.doubt == Some(v) {
            *self = Self { said: Some(v), doubt: None };
            return self.said;
        }
        self.doubt = Some(v);
        None
    }
}

// ---------- the signal ----------

/// How a pattern lies on the signal: the match (1 is perfect, −1 perfect upside down) and the levels it gives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fit {
    pub score: f32,
    /// Signal per unit of the pattern, negative when the signal is upside down.
    pub unit: f32,
    /// What a tuning error adds.
    pub dc: f32,
}

/// Demodulated audio through a mode's matched filter, kept while a frame needs it. Positions are in samples from the
/// start of the stream; symbols rarely fall on whole ones, so it is read between them.
pub(crate) struct Track {
    pub rate: f64,
    pub sps: f64,
    filter: Vec<f32>,
    hist: Vec<f32>,
    buf: Vec<f32>,
    base: u64,
}

impl Track {
    pub fn new(rate: f64, filter: Vec<f32>) -> Self {
        Self::with_symbols(rate, SYMBOL_RATE, filter)
    }

    pub fn with_symbols(rate: f64, symbol_rate: f64, filter: Vec<f32>) -> Self {
        Self { rate, sps: rate / symbol_rate, hist: vec![0.0; filter.len()], filter, buf: Vec::new(), base: 0 }
    }

    pub fn push(&mut self, audio: &[f32]) {
        let n = self.filter.len();
        for &a in audio {
            self.hist.rotate_left(1);
            self.hist[n - 1] = a;
            self.buf.push(self.filter.iter().zip(&self.hist).map(|(h, x)| h * x).sum());
        }
    }

    pub fn end(&self) -> f64 {
        (self.base + self.buf.len() as u64) as f64
    }

    /// The position `symbols` before the newest sample.
    pub fn back(&self, symbols: f64) -> f64 {
        self.end() - symbols * self.sps - 3.0
    }

    pub fn seconds(&self, pos: f64) -> f64 {
        pos / self.rate
    }

    /// Everything before `pos` may go.
    pub fn forget(&mut self, pos: f64) {
        let drop = ((pos - 4.0).max(0.0) as u64).saturating_sub(self.base).min(self.buf.len() as u64);
        // in larger pieces, because each moves the rest of the buffer
        if drop > 2048 {
            self.buf.drain(..drop as usize);
            self.base += drop;
        }
    }

    fn at(&self, pos: f64) -> f32 {
        let p = pos - self.base as f64;
        let i = p.max(0.0) as usize;
        match (self.buf.get(i), self.buf.get(i + 1)) {
            (Some(a), Some(b)) => a + (b - a) * (p - i as f64) as f32,
            _ => 0.0,
        }
    }

    /// The least-squares fit of a pattern whose first symbol is at `pos`.
    pub fn fit(&self, pos: f64, pattern: &[f32]) -> Fit {
        let n = pattern.len() as f32;
        let (mut sv, mut svv, mut sp, mut spp, mut spv) = (0f32, 0f32, 0f32, 0f32, 0f32);
        for (k, &p) in pattern.iter().enumerate() {
            let v = self.at(pos + k as f64 * self.sps);
            sv += v;
            svv += v * v;
            sp += p;
            spp += p * p;
            spv += p * v;
        }
        let (vv, pp, pv) = (svv - sv * sv / n, spp - sp * sp / n, spv - sp * sv / n);
        if vv <= 1e-12 {
            return Fit { score: 0.0, unit: 0.0, dc: 0.0 };
        }
        let unit = pv / pp;
        Fit { score: pv / (vv * pp).sqrt(), unit, dc: (sv - unit * sp) / n }
    }

    /// The best fit within a sample of `pos`.
    pub fn settle(&self, pos: f64, pattern: &[f32]) -> (f64, Fit) {
        (-4..=4)
            .map(|q| pos + q as f64 * 0.25)
            .map(|p| (p, self.fit(p, pattern)))
            .max_by(|a, b| a.1.score.abs().total_cmp(&b.1.score.abs()))
            .unwrap()
    }

    /// The first place in `from..to` where the pattern fits at least as well as `least`, either way up.
    pub fn hunt(&self, from: f64, to: f64, pattern: &[f32], least: f32) -> Option<(f64, Fit)> {
        let mut p = from.ceil();
        while p < to {
            if self.fit(p, pattern).score.abs() >= least {
                // the peak is within a symbol of the first good sample
                let score = |x: f64| self.fit(x, pattern).score.abs();
                let best = (0..self.sps.ceil() as usize).map(|k| p + k as f64).filter(|x| *x < to + 1.0);
                let best = best.max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap_or(p);
                return Some(self.settle(best, pattern));
            }
            p += 1.0;
        }
        None
    }

    /// The levels again, from the `n` symbols at `pos`, each taken for the nearest of the four: a sync of 8 or 10
    /// symbols alone gives them too roughly.
    pub fn refine(&self, pos: f64, n: usize, fit: &Fit) -> Fit {
        let nearest = |v: f32| if v.abs() > 2.0 { 3f32 } else { 1.0 }.copysign(v);
        let taken: Vec<f32> = (0..n).map(|k| nearest(self.symbol(pos + k as f64 * self.sps, fit))).collect();
        let again = self.fit(pos, &taken);
        if again.unit == 0.0 { *fit } else { Fit { score: fit.score, ..again } }
    }

    /// How many steps of `symbols` lie between two positions, when it is a whole number of them and at most `most`.
    /// Frames of one transmission follow each other so; what fits a sync by chance does not.
    pub fn steps(&self, from: f64, to: f64, symbols: usize, most: i64) -> Option<i64> {
        let step = symbols as f64 * self.sps;
        let n = ((to - from) / step).round();
        ((1..=most).contains(&(n as i64)) && (to - from - n * step).abs() < self.sps).then_some(n as i64)
    }

    /// A symbol's value in the pattern's units.
    pub fn symbol(&self, pos: f64, fit: &Fit) -> f32 {
        (self.at(pos) - fit.dc) / fit.unit
    }

    /// `n` symbols from `pos` in the pattern's units, for the picture of the levels.
    pub fn levels(&self, pos: f64, n: usize, fit: &Fit) -> Vec<f32> {
        (0..n).map(|k| self.symbol(pos + k as f64 * self.sps, fit)).collect()
    }

    /// `n` four-level symbols from `pos` as soft bits (positive is 1): +3 is 01, +1 is 00, −1 is 10, −3 is 11 in all
    /// the four-level modes.
    pub fn soft_dibits(&self, pos: f64, n: usize, fit: &Fit) -> Vec<f32> {
        (0..n)
            .flat_map(|k| {
                let v = self.symbol(pos + k as f64 * self.sps, fit);
                // clamped, so that one click of the FM demodulator does not outweigh its neighbours
                [(-v).clamp(-2.0, 2.0), (v.abs() - 2.0).clamp(-1.0, 1.0)]
            })
            .collect()
    }
}

/// `n` bits of `v`, the first in the top one.
pub(crate) fn bits_msb(v: u64, n: usize) -> Vec<u8> {
    (0..n).rev().map(|i| ((v >> i) & 1) as u8).collect()
}

pub(crate) fn hard(soft: &[f32]) -> u64 {
    soft.iter().fold(0, |a, &s| (a << 1) | (s > 0.0) as u64)
}

pub(crate) fn number(bits: &[u8]) -> u64 {
    bits.iter().fold(0, |a, &b| (a << 1) | b as u64)
}

/// Which of `words` (the first bit in the top one of `n`) lies nearest to the soft bits.
pub(crate) fn nearest(soft: &[f32], words: impl Iterator<Item = u32>) -> usize {
    let n = soft.len();
    let score = |w: u32| soft.iter().enumerate().map(|(k, &s)| if (w >> (n - 1 - k)) & 1 == 1 { s } else { -s }).sum::<f32>();
    words.map(score).enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(i, _)| i)
}

// ---------- coding ----------

/// The remainder that `width` CRC bits carry, over single bits: `poly` without its top term.
pub(crate) fn crc_bits(bits: &[u8], width: usize, poly: u32, init: u32) -> u32 {
    bits.iter().fold(init, |r, &b| {
        let feed = ((r >> (width - 1)) ^ b as u32) & 1 == 1;
        ((r << 1) & ((1 << width) - 1)) ^ if feed { poly } else { 0 }
    })
}

/// The frequency response of a root raised cosine, at `f` symbol rates.
pub(crate) fn root_raised_cosine(f: f64, rolloff: f64) -> f64 {
    let over = (f - (1.0 - rolloff) / 2.0) / rolloff;
    if over >= 1.0 { 0.0 } else { (std::f64::consts::FRAC_PI_2 * over.max(0.0)).cos() }
}

/// A filter made from its frequency response (at `f` symbol rates, nothing over `band`), `reach` symbols to each
/// side. Its sum is one.
pub(crate) fn shaped(sps: f64, reach: f64, band: f64, response: impl Fn(f64) -> f64) -> Vec<f32> {
    const STEPS: usize = 500;
    let half = (reach * sps).round() as i64;
    let steps: Vec<(f64, f64)> = (0..STEPS).map(|k| (k as f64 + 0.5) / STEPS as f64 * band).map(|f| (f, response(f))).collect();
    let at = |t: f64| steps.iter().map(|(f, r)| r * (2.0 * std::f64::consts::PI * f * t).cos()).sum::<f64>();
    let h: Vec<f64> = (-half..=half).map(|n| at(n as f64 / sps)).collect();
    let sum: f64 = h.iter().sum();
    h.iter().map(|v| (v / sum) as f32).collect()
}

/// The extended Golay code (24,12) in the form YSF, P25 and DMR use: 12 data bits, 11 of the remainder by
/// x¹¹+x¹⁰+x⁶+x⁵+x⁴+x²+1, and one of even parity.
pub(crate) fn golay24(data: u32) -> u32 {
    let mut r = data << 11;
    for i in (11..23).rev() {
        if (r >> i) & 1 == 1 {
            r ^= 0xC75 << (i - 11);
        }
    }
    let w = ((data << 11) | r) << 1;
    w | (w.count_ones() & 1)
}

/// The rate 1/2 convolutional code whose two outputs `polys` give (bit i is the input i steps ago).
pub(crate) fn conv_encode(bits: &[u8], polys: [u32; 2]) -> Vec<u8> {
    let mut reg = 0u32;
    bits.iter()
        .flat_map(|&b| {
            reg = (reg << 1) | b as u32;
            polys.map(|p| ((reg & p).count_ones() & 1) as u8)
        })
        .collect()
}

/// Its soft Viterbi decoder; `memory` is how many earlier bits the code remembers. It starts and ends at zero, so the
/// last `memory` of the bits returned are the tail.
pub(crate) fn viterbi(soft: &[f32], polys: [u32; 2], memory: u32) -> Vec<u8> {
    let states = 1usize << memory;
    let level = |r: u32, p: u32| if (r & p).count_ones() & 1 == 1 { 1.0 } else { -1.0 };
    let outs: Vec<[f32; 2]> = (0..2 * states as u32).map(|r| polys.map(|p| level(r, p))).collect();
    let mut metric = vec![f32::MIN; states];
    metric[0] = 0.0;
    let mut decisions = Vec::with_capacity(soft.len() / 2);
    for r in soft.chunks_exact(2) {
        let mut next = vec![f32::MIN; states];
        let mut from = vec![0u8; states];
        for (s, &m) in metric.iter().enumerate().filter(|(_, m)| **m > f32::MIN) {
            for b in 0..2 {
                let reg = (s << 1) | b;
                let v = m + r[0] * outs[reg][0] + r[1] * outs[reg][1];
                let to = reg & (states - 1);
                if v > next[to] {
                    next[to] = v;
                    from[to] = (s >> (memory - 1)) as u8; // the bit that falls out tells where the path came from
                }
            }
        }
        metric = next;
        decisions.push(from);
    }
    let mut s = 0usize;
    let mut bits = vec![0u8; decisions.len()];
    for (b, from) in bits.iter_mut().zip(&decisions).rev() {
        *b = (s & 1) as u8;
        s = (s >> 1) | ((from[s] as usize) << (memory - 1));
    }
    bits
}

// ---------- synthesis (tests and the demo) ----------

pub(crate) struct Lcg(pub u64);

impl Lcg {
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }
    pub fn bit(&mut self) -> u8 {
        (self.next() > 0.0) as u8
    }
}

/// Where and how a synthetic transmission goes on air.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Air {
    pub seconds: f64,
    pub fs: f64,
    pub offset_hz: f64,
    pub noise: f32,
    /// How much faster than ours the transmitter's symbol clock is.
    pub drift_ppm: f64,
    pub start_s: f64,
}

/// The noise (as `Air::noise`) that leaves a signal of `power` (0.09 for FM at 0.3) `snr_db` over it within `band_hz`.
#[cfg(test)]
pub(crate) fn noise_for(snr_db: f64, power: f64, band_hz: f64, fs: f64) -> f32 {
    let total = power / 10f64.powf(snr_db / 10.0) * fs / band_hz;
    // uniform from −½ to ½ in each part: a variance of 1/12
    (6.0 * total).sqrt() as f32
}

/// The levels of a mode in `synth`'s transmission: clean, with a tuning error and the transmitter's clock off, and
/// through noise as well, MER falling with the noise only.
#[cfg(test)]
pub(crate) fn check_levels(modulation: &str, channel_hz: f64, seconds: f64, synth: impl Fn(&Air, &mut Lcg) -> Vec<Complex32>) {
    const FS: f64 = 240_000.0;
    let mer = |snr_db: f64, tuned: f64, drift_ppm: f64| {
        let noise = noise_for(snr_db, 0.09, channel_hz, FS);
        let air = Air { seconds, fs: FS, offset_hz: 30e3 + tuned, noise, drift_ppm, start_s: 0.2 };
        let s = report(&synth(&air, &mut Lcg(7)), FS, 30e3).unwrap_or_else(|| panic!("{modulation}: nothing at {snr_db} dB"));
        let k = s.constellation().unwrap_or_else(|| panic!("{modulation}: no levels at {snr_db} dB"));
        assert_eq!((k.modulation, k.dims), (modulation, 1));
        k.mer_db
    };
    // the signal to noise ratio in the channel
    let (clean, off, noisy) = (mer(40.0, 0.0, 0.0), mer(40.0, 700.0, 40.0), mer(9.0, 700.0, 40.0));
    assert!(clean > 18.0 && off > clean - 3.0 && noisy < clean - 6.0 && noisy > 3.0, "{modulation}: {clean} {off} {noisy}");
}

/// Samples a symbol that pulses are given at.
pub(crate) const PULSE_SPS: usize = 10;

/// Symbols as pulses (whose sum is one), as FM of `unit_hz` a unit. The carrier is on only while they last.
pub(crate) fn modulate(symbols: &[f32], pulse: &[f32], unit_hz: f64, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    modulate_at(SYMBOL_RATE, symbols, pulse, unit_hz, air, g)
}

pub(crate) fn modulate_at(symbol_rate: f64, symbols: &[f32], pulse: &[f32], unit_hz: f64, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    let half = pulse.len() / 2;
    let mut freq = vec![0f32; symbols.len() * PULSE_SPS + pulse.len()];
    for (k, &s) in symbols.iter().enumerate() {
        for (j, &p) in pulse.iter().enumerate() {
            freq[k * PULSE_SPS + j] += s * p * PULSE_SPS as f32;
        }
    }
    let rate = symbol_rate * PULSE_SPS as f64 * (1.0 + air.drift_ppm * 1e-6);
    let mut phase = 0f64;
    (0..(air.seconds * air.fs) as usize)
        .map(|i| {
            let at = (i as f64 / air.fs - air.start_s) * rate;
            let n = Complex32::new(air.noise * g.next(), air.noise * g.next());
            if at < 0.0 || at >= (symbols.len() * PULSE_SPS) as f64 {
                return n;
            }
            phase += 2.0 * std::f64::consts::PI * (air.offset_hz + unit_hz * freq[at as usize + half] as f64) / air.fs;
            phase %= 2.0 * std::f64::consts::PI;
            Complex32::from_polar(0.3, phase as f32) + n
        })
        .collect()
}

/// The demo's channels: one transmission in a mode, as `Call::mode` names it (D-STAR when it is none of them), from call
/// signs and numbers that belong to nobody. Every call starts at 0.15 s and ends just before the capture does. NXDN is
/// the slow one, for 6.25 kHz.
pub fn synth_capture_of(mode: &str, seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let synth = match mode {
        ysf::MODE => ysf::synth_capture,
        p25::MODE => p25::synth_capture,
        nxdn::MODE => nxdn::synth_capture,
        dpmr::MODE => dpmr::synth_capture,
        m17::MODE => m17::synth_capture,
        _ => dstar::synth_capture,
    };
    synth(seconds, fs, offset_hz, noise, seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 240_000.0;

    #[test]
    fn coding_round_trips() {
        let mut g = Lcg(1);
        for (polys, memory) in [([0b111, 0b101], 2), ([0b11001, 0b10111], 4)] {
            let mut bits: Vec<u8> = (0..120).map(|_| g.bit()).collect();
            bits.extend(vec![0; memory as usize]);
            let mut soft: Vec<f32> = conv_encode(&bits, polys).iter().map(|&b| 2.0 * b as f32 - 1.0).collect();
            for i in (7..soft.len()).step_by(23) {
                soft[i] = -soft[i];
            }
            assert_eq!(viterbi(&soft, polys, memory), bits);
        }
        assert!((1..4096).all(|d| golay24(d).count_ones() >= 8));
    }

    #[test]
    fn names_are_cleaned_and_checked() {
        assert_eq!(name(b"N0CALL B"), Some("N0CALL B".into()));
        assert_eq!(name(b"N0CA   B"), Some("N0CA B".into()));
        assert_eq!(name(b"        "), None);
        assert_eq!(name(b"N0C\x01LL  "), None);
    }

    #[test]
    fn the_demo_channel() {
        let fs = 2_000_000.0;
        let x = synth_capture_of(dstar::MODE, 1.5, fs, 300e3, 0.05, 5);
        let s = report(&x, fs, 300e3).expect("a header");
        assert_eq!((s.modes.as_slice(), s.calls.len()), (["D-STAR"].as_slice(), 1), "{s:?}");
        assert_eq!(s.calls[0].from.as_deref(), Some("N0CALL/DEMO"));
        assert!(s.calls[0].ended && s.calls[0].last_s < 1.5);
        assert!((s.seconds - 1.5).abs() < 1e-6);
    }

    #[test]
    fn a_demo_of_every_mode() {
        for (mode, seconds) in [("D-STAR", 1.5), ("YSF", 1.5), ("P25", 1.5), ("NXDN", 2.0), ("dPMR", 2.0), ("M17", 1.5)] {
            let s = report(&synth_capture_of(mode, seconds, FS, 30e3, 0.05, 5), FS, 30e3).expect(mode);
            assert_eq!((s.modes.as_slice(), s.calls.len()), ([mode].as_slice(), 1), "{s:?}");
            let c = &s.calls[0];
            assert!(c.ended && c.from.is_some() && c.to.is_some() && c.first_s > 0.1 && c.last_s < seconds, "{c:?}");
            assert_eq!((s.nacs.is_empty(), s.rans.is_empty(), s.colours.is_empty()), (mode != "P25", mode != "NXDN", mode != "dPMR"));
        }
    }

    #[test]
    fn sample_rates_that_are_no_multiple_of_the_symbols() {
        for (mode, fs) in [("NXDN", 2.28e6), ("dPMR", 4.56e6), ("M17", 2.28e6), ("M17", 20e6)] {
            let offset = -0.2 * fs;
            let s = report(&synth_capture_of(mode, 1.3, fs, offset, 0.1, 5), fs, offset + 300.0).expect(mode);
            assert_eq!((s.modes.as_slice(), s.calls.len()), ([mode].as_slice(), 1), "{fs} {s:?}");
            assert!(s.calls[0].ended && s.calls[0].from.is_some() && s.calls[0].to.is_some(), "{fs} {s:?}");
        }
    }

    #[test]
    fn a_narrow_channel_beside_a_stronger_one() {
        // 6.25 kHz apart, the other one 10 dB stronger and of the other mode
        for (mode, beside) in [("NXDN", "dPMR"), ("dPMR", "NXDN")] {
            let mut x = synth_capture_of(mode, 2.0, FS, 30e3, 0.05, 5);
            let other = synth_capture_of(beside, 2.0, FS, 36_250.0, 0.0, 6);
            x.iter_mut().zip(&other).for_each(|(a, b)| *a += b * 3.16);
            let s = report(&x, FS, 30e3).expect(mode);
            assert_eq!((s.modes.as_slice(), s.calls.len(), s.calls[0].ended), ([mode].as_slice(), 1, true), "{s:?}");
        }
    }

    /// A minute of a mode on a channel of its own, and what every decoder makes of it, DMR's included.
    fn a_minute_of(mode: &str) -> (Summary, Option<crate::dmr::Summary>) {
        let (fs, offset) = (96_000.0, 12e3);
        let x = match mode {
            "DMR" => crate::dmr::synth_capture(60.0, fs, offset, 0.1, 4),
            // the fast NXDN, which has no demo
            "NXDN96" => {
                let air = Air { seconds: 60.0, fs, offset_hz: offset, noise: 0.1, drift_ppm: 0.0, start_s: 0.15 };
                nxdn::synth(&nxdn::DEMO, nxdn::FAST, 370, &air, &mut Lcg(4))
            }
            m => synth_capture_of(m, 60.0, fs, offset, 0.1, 4),
        };
        (report(&x, fs, offset).unwrap_or_default(), crate::dmr::report(&x, fs, offset))
    }

    #[test]
    fn look_alikes_with_4800_symbols() {
        for mode in ["D-STAR", "YSF", "P25", "M17"] {
            let (s, dmr) = a_minute_of(mode);
            assert_eq!((s.modes.as_slice(), s.calls.len()), ([mode].as_slice(), 1), "{s:?}");
            // DMR's sync fits M17 and YSF now and then (2.5 and 0.6 bursts a minute), but never with a call or a
            // colour code: without either the app lets the other mode win
            assert!(dmr.is_none_or(|d| d.calls.is_empty() && d.colour_codes.is_empty()), "{mode}");
        }
        let (s, dmr) = a_minute_of("DMR");
        assert!(s.frames == 0 && dmr.is_some_and(|d| d.calls.len() == 2), "{s:?}");
    }

    #[test]
    fn look_alikes_among_the_narrow_modes() {
        for (mode, named) in [("NXDN", "NXDN"), ("NXDN96", "NXDN"), ("dPMR", "dPMR")] {
            let (s, dmr) = a_minute_of(mode);
            assert_eq!((s.modes.as_slice(), s.calls.len()), ([named].as_slice(), 1), "{s:?}");
            assert!(dmr.is_none(), "{mode}");
        }
    }

    #[test]
    fn what_a_transmission_repeats_settles() {
        let mut s = Steady::new();
        assert_eq!([s.hear(5, false), s.hear(5, false), s.hear(6, false), s.hear(5, false)], [None, Some(5), None, Some(5)]);
        assert_eq!([s.hear(7, true), s.hear(7, false)], [Some(7), Some(7)]);
    }

    #[test]
    fn a_later_frame_extends_its_call() {
        let mut s = Summary::default();
        let sign = |t: f64, from: Option<&str>, end: bool| {
            Sign { mode: "YSF", first_s: t, last_s: t + 0.1, call: true, from: from.map(Into::into), end, ..Sign::default() }
        };
        s.add(sign(0.0, None, false));
        s.add(sign(0.1, Some("N0CALL"), false));
        s.add(sign(0.2, None, true));
        assert_eq!((s.calls.len(), s.calls[0].from.as_deref(), s.calls[0].ended), (1, Some("N0CALL"), true));
        // an end with nobody talking adds nothing; another voice, or the same one much later, is a new call
        s.add(sign(0.4, None, true));
        assert_eq!(s.calls.len(), 1);
        s.add(sign(1.0, Some("N0CALL"), false));
        s.add(sign(2.0, Some("Q0TEST"), false));
        s.add(sign(30.0, Some("Q0TEST"), false));
        assert_eq!(s.calls.len(), 4);
        assert_eq!(s.frames, 7);
    }

    #[test]
    fn modes_one_after_another() {
        let mut x = crate::dstar::synth_capture(1.5, FS, 30e3, 0.05, 1);
        x.extend(crate::ysf::synth_capture(1.5, FS, 30e3, 0.05, 2));
        x.extend(crate::p25::synth_capture(1.5, FS, 30e3, 0.05, 3));
        x.extend(crate::m17::synth_capture(1.5, FS, 30e3, 0.05, 4));
        x.extend(crate::nxdn::synth_capture(1.5, FS, 30e3, 0.05, 5));
        x.extend(crate::dpmr::synth_capture(1.5, FS, 30e3, 0.05, 6));
        let s = report(&x, FS, 30e3).expect("frames");
        // the one with the most frames comes first
        assert_eq!(s.modes, ["M17", "YSF", "NXDN", "P25", "dPMR", "D-STAR"]);
        assert_eq!(s.calls.len(), 6, "{s:?}");
        assert!(s.calls.iter().all(|c| c.ended && c.from.is_some() && c.to.is_some()), "{s:?}");
        assert!(s.calls.windows(2).all(|w| w[0].last_s < w[1].first_s));
        // in pieces of any length the result is the same
        let mut l = Listener::new(FS, 30e3);
        let pushed: usize = x.chunks(1777).map(|c| l.push(c)).sum();
        assert_eq!((l.summary.frames, pushed), (s.frames, s.frames as usize));
    }

    /// Noise shaped like a voice, as FM.
    fn analogue_voice(seconds: f64, offset_hz: f64, g: &mut Lcg) -> Vec<Complex32> {
        let (mut low, mut high, mut phase) = (0f64, 0f64, 0f64);
        (0..(seconds * FS) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                let pitch = 2.0 * std::f64::consts::PI * (120.0 + 15.0 * (2.0 * t).sin()) * t;
                let buzz: f64 = (1..25).map(|k| (k as f64 * pitch).sin() / k as f64).sum();
                low += 0.05 * (buzz + 6.0 * g.next() as f64 - low);
                high += 0.008 * (low - high);
                let syllable = (2.0 * std::f64::consts::PI * 3.0 * t).sin().max(0.0);
                phase += 2.0 * std::f64::consts::PI * (offset_hz + 2500.0 * syllable * (low - high).clamp(-1.0, 1.0)) / FS;
                Complex32::from_polar(0.3, phase as f32) + Complex32::new(0.05 * g.next(), 0.05 * g.next())
            })
            .collect()
    }

    #[test]
    fn other_signals_give_nothing() {
        let mut g = Lcg(9);
        let noise: Vec<Complex32> = (0..(20.0 * FS) as usize).map(|_| Complex32::new(0.2 * g.next(), 0.2 * g.next())).collect();
        assert!(report(&noise, FS, 30e3).is_none(), "noise");
        assert!(report(&analogue_voice(10.0, 30e3, &mut g), FS, 30e3).is_none(), "analogue voice");
        assert!(report(&crate::dmr::synth_capture(6.0, FS, 30e3, 0.05, 4), FS, 30e3).is_none(), "DMR");
        assert!(report(&crate::rs41::synth_capture(1.0, 2.0, 600.3, 6.0, FS, 30e3, 0.05, 3), FS, 30e3).is_none(), "RS41");
        // and DMR's decoder stays silent on these
        for x in [crate::dstar::synth_capture(1.5, FS, 30e3, 0.05, 1), crate::ysf::synth_capture(1.5, FS, 30e3, 0.05, 2)] {
            assert!(crate::dmr::report(&x, FS, 30e3).is_none_or(|s| s.calls.is_empty()));
        }
    }
}
