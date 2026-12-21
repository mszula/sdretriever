//! Digital voice besides DMR: D-STAR (dstar.rs) and Yaesu System Fusion (ysf.rs), which radio amateurs use, and
//! P25 Phase 1 (p25.rs), used by emergency services and others in North America, Australia and elsewhere. What comes
//! out is who talks to whom. Voice is never decoded, nor is anything encrypted.
//!
//! All three send 4800 symbols a second in a 12.5 kHz channel, so one FM receiver feeds three decoders, and each
//! looks for its own frames. A mode counts only when its own check passed (D-STAR: the header's CRC; YSF: the FICH's
//! Golay code and CRC; P25: the NID's BCH code), never because of a sync pattern alone.
//!
//! This file has what they share: the matched filter with the search for a sync pattern, the Viterbi decoder, the
//! Golay code, the list of calls and the synthetic signals.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::receiver::{Mode, Receiver, Squelch};
use crate::{dstar, p25, ysf};

pub const SYMBOL_RATE: f64 = 4800.0;
/// Silence after which the same people talking again is another call.
const CALL_GAP_S: f64 = 10.0;

// ---------- what was heard ----------

/// A call heard: who to whom, from the first to the last sign of it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Call {
    /// "D-STAR", "YSF" or "P25"
    pub mode: &'static str,
    /// Call sign (D-STAR with its suffix, as in "N0CALL/ABCD") or P25 radio ID.
    pub from: Option<String>,
    /// Call sign, "CQCQCQ" or "ALL" for everybody, a D-STAR gateway command, or a P25 talkgroup or radio ID.
    pub to: Option<String>,
    /// Repeaters, reflectors or gateways named on air.
    pub via: Vec<String>,
    pub group: Option<bool>,
    /// Only P25 says; the amateur modes have no such field.
    pub encrypted: Option<bool>,
    pub emergency: bool,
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
    pub calls: Vec<Call>,
    pub seconds: f64,
}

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
    pub end: bool,
}

impl Summary {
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
        match last.filter(|c| !c.ended && s.first_s - c.last_s < CALL_GAP_S && agrees(&c.from, &s.from) && agrees(&c.to, &s.to)) {
            Some(c) => {
                c.from = c.from.take().or(s.from);
                c.to = c.to.take().or(s.to);
                c.group = c.group.or(s.group);
                c.encrypted = s.encrypted.or(c.encrypted);
                c.emergency |= s.emergency;
                c.ended |= s.end;
                c.last_s = c.last_s.max(s.last_s);
                for v in s.via {
                    if !c.via.contains(&v) {
                        c.via.push(v);
                    }
                }
            }
            // an end alone (P25 repeaters send them while nobody talks) is not a call
            None if s.end && s.from.is_none() && s.to.is_none() => {}
            None => self.calls.push(Call {
                mode: s.mode,
                from: s.from,
                to: s.to,
                via: s.via,
                group: s.group,
                encrypted: s.encrypted,
                emergency: s.emergency,
                first_s: s.first_s,
                last_s: s.last_s,
                ended: s.end,
            }),
        }
    }
}

/// The whole chain: IQ around a channel in, calls out.
pub struct Listener {
    rx: Receiver,
    dstar: dstar::Decoder,
    ysf: ysf::Decoder,
    p25: p25::Decoder,
    fs: f64,
    samples: u64,
    /// How often each NAC came.
    nacs: Vec<(u16, u32)>,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        let rx = Receiver::new(fs, offset_hz, Mode::Nfm, 12_500.0, Squelch::Off);
        let rate = rx.audio_rate;
        Self {
            rx,
            dstar: dstar::Decoder::new(rate),
            ysf: ysf::Decoder::new(rate),
            p25: p25::Decoder::new(rate),
            fs,
            samples: 0,
            nacs: Vec::new(),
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
            self.summary.add(f.sign());
        }
        for f in self.p25.push(&audio) {
            match self.nacs.iter_mut().find(|(n, _)| *n == f.nac) {
                Some((_, count)) => *count += 1,
                None => self.nacs.push((f.nac, 1)),
            }
            self.summary.add(f.sign());
        }
        self.nacs.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
        self.summary.nacs = self.nacs.iter().map(|&(n, _)| n).collect();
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
        Self { rate, sps: rate / SYMBOL_RATE, hist: vec![0.0; filter.len()], filter, buf: Vec::new(), base: 0 }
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

    /// A symbol's value in the pattern's units.
    pub fn symbol(&self, pos: f64, fit: &Fit) -> f32 {
        (self.at(pos) - fit.dc) / fit.unit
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

/// Samples a symbol that pulses are given at.
pub(crate) const PULSE_SPS: usize = 10;

/// Symbols as pulses (whose sum is one), as FM of `unit_hz` a unit. The carrier is on only while they last.
pub(crate) fn modulate(symbols: &[f32], pulse: &[f32], unit_hz: f64, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    let half = pulse.len() / 2;
    let mut freq = vec![0f32; symbols.len() * PULSE_SPS + pulse.len()];
    for (k, &s) in symbols.iter().enumerate() {
        for (j, &p) in pulse.iter().enumerate() {
            freq[k * PULSE_SPS + j] += s * p * PULSE_SPS as f32;
        }
    }
    let rate = SYMBOL_RATE * PULSE_SPS as f64 * (1.0 + air.drift_ppm * 1e-6);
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

/// The demo channel: a D-STAR transmission through a repeater, from a call sign that belongs to nobody.
pub fn synth_capture(seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    dstar::synth_capture(seconds, fs, offset_hz, noise, seed)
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
        let x = synth_capture(1.5, fs, 300e3, 0.05, 5);
        let s = report(&x, fs, 300e3).expect("a header");
        assert_eq!((s.modes.as_slice(), s.calls.len()), (["D-STAR"].as_slice(), 1), "{s:?}");
        assert_eq!(s.calls[0].from.as_deref(), Some("N0CALL/DEMO"));
        assert!(s.calls[0].ended && s.calls[0].last_s < 1.5);
        assert!((s.seconds - 1.5).abs() < 1e-6);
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
        let s = report(&x, FS, 30e3).expect("frames");
        // the one with the most frames comes first
        assert_eq!(s.modes, ["YSF", "P25", "D-STAR"]);
        assert_eq!(s.calls.len(), 3, "{s:?}");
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
