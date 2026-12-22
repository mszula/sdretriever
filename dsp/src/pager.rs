//! Pagers: POCSAG (pocsag.rs) and FLEX (flex.rs), the one-way radio that sends short messages to small receivers.
//! Hospitals, fire brigades and businesses use them on their own channels, and some countries have public networks.
//! What comes out is what the network is: the protocol, its speed, how busy it is and how many different receivers it
//! calls. Addresses are read only to tell the receivers apart and count them, and are never kept or shown. Messages are
//! not read at all: what a page carries (a tone, digits or text) comes from its address or vector word.
//!
//! Both are FSK in a 12.5 kHz channel (POCSAG ±4.5 kHz at 512, 1200 or 2400 bit/s; FLEX ±4.8 kHz at 1600 or 3200
//! symbols a second, with two or four levels), so one FM receiver feeds both. Their words share a code: BCH(31,21)
//! with an even parity bit, which puts up to two wrong bits right.

use std::collections::HashSet;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::receiver::{Mode, Receiver, Squelch};
use crate::voice::{Air, Lcg, PULSE_SPS, modulate_at, shaped};
use crate::{flex, pocsag};

/// The channel filter: a little wider than 12.5 kHz, so that FLEX's outer tones at 3200 symbols a second survive it.
const CHANNEL_HZ: f64 = 14_000.0;

/// What a page carries, as its address (POCSAG, by the usual function bits) or its vector word (FLEX) says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tone,
    Numeric,
    Alpha,
    /// FLEX: binary data, instructions and secure messages; POCSAG: function bits that say neither.
    Other,
}

/// A page heard: whom it went to (only to count them) and what it carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub to: u64,
    pub kind: Kind,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// "POCSAG" or "FLEX", the one heard most first.
    pub protocols: Vec<&'static str>,
    /// POCSAG's bit rates and FLEX's symbol rates, the most heard first.
    pub rates: Vec<u32>,
    /// FLEX: two or four levels.
    pub levels: Option<u8>,
    /// Words that passed their check.
    pub words: u32,
    /// POCSAG batches and FLEX frames.
    pub batches: u32,
    pub pages: u32,
    /// Different receivers among them.
    pub receivers: u32,
    pub tone: u32,
    pub numeric: u32,
    pub alpha: u32,
    pub other: u32,
    /// FLEX: the cycle (0-14) and frame (0-127) of the last frame, which keep the network's time.
    pub cycle: Option<u8>,
    pub frame: Option<u8>,
    pub seconds: f64,
    #[serde(skip)]
    seen: HashSet<u64>,
    #[serde(skip)]
    per_protocol: Vec<(&'static str, u32)>,
    #[serde(skip)]
    per_rate: Vec<(u32, u32)>,
    /// Each protocol's symbols in levels, by how many levels they were sent in.
    #[serde(skip)]
    points: Vec<(&'static str, u8, Vec<f32>)>,
}

/// Symbols kept for the picture.
const MOST_POINTS: usize = 20_000;

fn count<T: Copy + PartialEq>(list: &mut Vec<(T, u32)>, v: T, n: u32) -> Vec<T> {
    match list.iter_mut().find(|(x, _)| *x == v) {
        Some(e) => e.1 += n,
        None => list.push((v, n)),
    }
    list.sort_by_key(|&(_, c)| std::cmp::Reverse(c));
    list.iter().map(|&(x, _)| x).collect()
}

impl Summary {
    fn heard(&mut self, protocol: &'static str, rate: u32, words: u32) {
        self.batches += 1;
        self.words += words;
        self.protocols = count(&mut self.per_protocol, protocol, words);
        self.rates = count(&mut self.per_rate, rate, words);
    }

    fn symbols(&mut self, protocol: &'static str, levels: u8, v: &[f32]) {
        let kept = match self.points.iter().position(|(p, l, _)| *p == protocol && *l == levels) {
            Some(i) => &mut self.points[i].2,
            None => {
                self.points.push((protocol, levels, Vec::new()));
                &mut self.points.last_mut().unwrap().2
            }
        };
        kept.extend_from_slice(v);
        if kept.len() > MOST_POINTS {
            kept.drain(..kept.len() - MOST_POINTS);
        }
    }

    /// The levels of the protocol heard most: two for POCSAG, two or four for FLEX.
    pub fn constellation(&self) -> Option<crate::constellation::Constellation> {
        let protocol = self.protocols.first()?;
        let (_, m, v) = self.points.iter().filter(|(p, _, _)| p == protocol).max_by_key(|(_, _, v)| v.len())?;
        crate::constellation::fsk(if *m == 4 { "fsk4" } else { "fsk2" }, v, *m as usize)
    }

    fn page(&mut self, protocol: u64, p: &Page) {
        self.pages += 1;
        if self.seen.insert(protocol << 60 | p.to) {
            self.receivers += 1;
        }
        match p.kind {
            Kind::Tone => self.tone += 1,
            Kind::Numeric => self.numeric += 1,
            Kind::Alpha => self.alpha += 1,
            Kind::Other => self.other += 1,
        }
    }
}

/// One capture: a channel `offset_hz` from the centre of `iq`. None when no batch or frame passed its checks.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Summary> {
    let mut rx = Receiver::new(fs, offset_hz, Mode::Nfm, CHANNEL_HZ, Squelch::Off);
    let mut audio = Vec::with_capacity((iq.len() as f64 * rx.audio_rate / fs) as usize + 16);
    for chunk in iq.chunks(1 << 18) {
        audio.extend(rx.process(chunk));
    }
    let rate = rx.audio_rate;
    let mut s = Summary { seconds: iq.len() as f64 / fs, ..Summary::default() };
    for baud in pocsag::RATES {
        let batches = pocsag::batches(&audio, rate, baud);
        for b in &batches {
            s.heard(pocsag::MODE, baud as u32, b.words.iter().flatten().count() as u32);
            s.symbols(pocsag::MODE, 2, &b.levels);
        }
        for p in pocsag::pages(&batches, baud) {
            s.page(0, &p);
        }
    }
    for f in flex::frames(&audio, rate) {
        s.heard(flex::MODE, f.speed, f.words);
        s.symbols(flex::MODE, f.levels, &f.symbols);
        s.levels = Some(f.levels);
        (s.cycle, s.frame) = (Some(f.cycle), Some(f.frame));
        for p in &f.pages {
            s.page(1, p);
        }
    }
    (s.batches > 0).then_some(s)
}

// ---------- the code both use ----------

/// x¹⁰+x⁹+x⁸+x⁶+x⁵+x³+1
const BCH_POLY: u32 = 0x769;

/// The remainder of a polynomial of 31 terms (bit 30 the highest).
fn remainder(mut v: u32) -> u32 {
    for i in (10..31).rev() {
        if v >> i & 1 == 1 {
            v ^= BCH_POLY << (i - 10);
        }
    }
    v & 0x3FF
}

/// A word as POCSAG sends it, the first bit in the top one: 21 bits of data, 10 of the code and the parity.
pub(crate) fn bch_encode(data: u32) -> u32 {
    let w = (data & 0x1F_FFFF) << 10;
    let w = (w | remainder(w)) << 1;
    w | (w.count_ones() & 1)
}

fn syndrome(w: u32) -> usize {
    (remainder(w >> 1) | (w.count_ones() & 1) << 10) as usize
}

/// The errors of at most two bits by their syndromes; 0 where there is none.
pub(crate) struct Bch(Vec<u32>);

impl Bch {
    pub fn new() -> Self {
        let mut table = vec![0u32; 2048];
        for a in 0..32 {
            table[syndrome(1 << a)] = 1 << a;
            for b in 0..a {
                table[syndrome(1 << a | 1 << b)] = 1 << a | 1 << b;
            }
        }
        Self(table)
    }

    /// The word put right, or None when more than two bits are wrong.
    pub fn correct(&self, w: u32) -> Option<u32> {
        match syndrome(w) {
            0 => Some(w),
            s => (self.0[s] != 0).then(|| w ^ self.0[s]),
        }
    }
}

// ---------- synthesis (tests and the demo) ----------

/// The pulse both send their symbols with: a raised cosine, which keeps the FM inside the channel.
pub(crate) fn pulse() -> Vec<f32> {
    shaped(PULSE_SPS as f64, 3.0, 1.0, |f| (std::f64::consts::FRAC_PI_2 * f).cos().powi(2))
}

pub(crate) fn fsk(symbol_rate: f64, levels: &[f32], unit_hz: f64, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    modulate_at(symbol_rate, levels, &pulse(), unit_hz, air, g)
}

/// The demo's channels: a POCSAG network at 1200 bit/s or a FLEX one at 1600, paging all the time with made-up
/// addresses.
pub fn synth_capture(protocol: &str, seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    // a FLEX frame after the receiver's first 0.1 s, which it keeps quiet while it settles; a POCSAG transmission
    // that began before the capture, so that it holds batches rather than the preamble
    let start_s = if protocol == flex::MODE { 0.15 } else { -0.5 };
    let air = Air { seconds, fs, offset_hz, noise, drift_ppm: 0.0, start_s };
    let mut g = Lcg(seed);
    if protocol == flex::MODE {
        let pages: Vec<flex::Sent> = (0..6).map(|k| flex::Sent { capcode: 0x3_1000 + 11 * k + (seed as u32 & 0xFF) * 16, kind: [3, 5, 2][k as usize % 3], words: [2, 5, 0][k as usize % 3] }).collect();
        let frame = (seed % 128) as u8;
        return flex::synth(0, &[(3, frame, pages.clone()), (3, (frame + 1) % 128, pages)], &air, &mut g);
    }
    let pages: Vec<pocsag::Sent> = (0..40)
        .map(|k| pocsag::Sent { address: 0x1_0000 + 9 * k + (seed as u32 & 0xFF) * 8, function: [0, 0, 3, 3][k as usize % 4], words: [0, 2, 4, 2][k as usize % 4] })
        .collect();
    pocsag::synth(&pages, 1200.0, &air, &mut g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_published_codewords_hold() {
        let code = Bch::new();
        for w in [pocsag::SYNC, pocsag::IDLE] {
            assert_eq!(syndrome(w), 0, "{w:08X}");
            assert_eq!(bch_encode(w >> 11), w);
        }
        let mut g = Lcg(3);
        for _ in 0..200 {
            let data = (0..21).fold(0u32, |v, _| v << 1 | g.bit() as u32);
            let w = bch_encode(data);
            let a = (g.next() + 0.5) as f64 * 31.99;
            let b = (g.next() + 0.5) as f64 * 31.99;
            let bad = w ^ (1 << a as u32) ^ (1 << b as u32);
            assert_eq!(code.correct(bad), Some(w));
        }
        // three wrong bits are not taken for a word
        assert!((0..32).filter_map(|a| code.correct(pocsag::IDLE ^ 0b111 << a.min(29))).all(|w| w != pocsag::IDLE));
    }

    #[test]
    fn the_demo_channel() {
        // at both rates the app captures narrow channels at
        for fs in [2_280_000.0, 4_560_000.0] {
            let x = synth_capture(pocsag::MODE, 1.5, fs, -300e3, 0.05, 9);
            let s = report(&x, fs, -300e3 + 800.0).expect("batches");
            assert_eq!((s.protocols.as_slice(), s.rates.as_slice()), ([pocsag::MODE].as_slice(), [1200].as_slice()), "{s:?}");
            assert!(s.batches >= 2 && s.pages >= 3 && s.receivers == s.pages, "{s:?}");
            assert!(s.alpha > 0 && s.numeric + s.tone > 0 && s.other == 0, "{s:?}");
            let s = report(&synth_capture(flex::MODE, 1.5, fs, 200e3, 0.05, 9), fs, 200e3).expect("a frame");
            assert_eq!((s.protocols.as_slice(), s.batches, s.pages, s.receivers), ([flex::MODE].as_slice(), 1, 6, 6), "{s:?}");
        }
    }

    #[test]
    fn the_symbol_levels() {
        // POCSAG's two levels, and FLEX's two and four, off tune and with the clock off. Far over the noise the
        // decoders' own filter sets the ceiling (it sums a symbol, which the transmitter's raised cosine spreads into
        // its neighbours), and FM's gain at these rates keeps the noise under it down to a few dB
        let fs = 2_280_000.0;
        let mer = |protocol: &str, mode: usize, snr_db: f64| {
            let start_s = if protocol == flex::MODE { 0.2 } else { -0.5 };
            let noise = crate::voice::noise_for(snr_db, 0.09, 12.5e3, fs);
            let air = Air { seconds: 2.5, fs, offset_hz: 900.0, noise, drift_ppm: 60.0, start_s };
            let mut g = Lcg(5);
            let x = if protocol == flex::MODE {
                let pages: Vec<flex::Sent> = (0..9).map(|k| flex::Sent { capcode: 0x3_2000 + 7 * k, kind: [3, 5, 2][k as usize % 3], words: [2, 5, 0][k as usize % 3] }).collect();
                flex::synth(mode, &[(3, 41, pages)], &air, &mut g)
            } else {
                let pages: Vec<pocsag::Sent> = (0..40).map(|k| pocsag::Sent { address: 0x1_0000 + 9 * k, function: [0, 0, 3, 3][k as usize % 4], words: [0, 2, 4, 2][k as usize % 4] }).collect();
                pocsag::synth(&pages, 1200.0, &air, &mut g)
            };
            let k = report(&x, fs, 0.0).and_then(|s| s.constellation()).unwrap_or_else(|| panic!("{protocol} {mode} at {snr_db} dB"));
            (k.modulation, k.mer_db)
        };
        for (protocol, mode, modulation) in [(pocsag::MODE, 0, "fsk2"), (flex::MODE, 0, "fsk2"), (flex::MODE, 3, "fsk4")] {
            let ((m, clean), (_, noisy)) = (mer(protocol, mode, 40.0), mer(protocol, mode, 5.0));
            assert_eq!(m, modulation);
            assert!(clean > 14.0 && noisy < clean - 2.0 && noisy > 8.0, "{protocol} {mode}: {clean} {noisy}");
        }
    }

    #[test]
    fn noise_and_voice_are_no_pager() {
        let fs = 240_000.0;
        let mut g = Lcg(11);
        let noise: Vec<Complex32> = (0..(1.5 * fs) as usize).map(|_| Complex32::new(0.3 * g.next(), 0.3 * g.next())).collect();
        assert!(report(&noise, fs, 0.0).is_none());
        for mode in ["D-STAR", "P25", "dPMR"] {
            let x = crate::voice::synth_capture_of(mode, 1.5, fs, 20e3, 0.05, 5);
            assert!(report(&x, fs, 20e3).is_none(), "{mode}");
        }
    }
}
