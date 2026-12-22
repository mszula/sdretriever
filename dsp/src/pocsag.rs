//! POCSAG (ITU-R M.584), the oldest paging code still on air: 2-FSK of ±4.5 kHz at 512, 1200 or 2400 bit/s. A
//! transmission opens with 576 bits of alternating preamble, then batches follow: a sync word and 16 words, two for each
//! of eight frames. A pager listens only to the frame its address ends in (the lowest three bits of the capcode). A word
//! is an address (flag 0: 18 bits of address and two function bits), a part of a message (flag 1: 20 bits) or idle.
//! What the function bits mean is up to the network, but most use 0 for digits and 3 for text, and an address that
//! no message follows is a tone only.
//!
//! The sync word is looked for in the FM audio through a matched filter, either way up; then the batch's words are
//! read and put right by their BCH code (pager.rs). A batch counts only when at least 14 of its 16 words passed.

use rustfft::num_complex::Complex32;

use crate::pager::{Bch, Kind, Page, bch_encode, fsk};
use crate::voice::{Air, Lcg, Track};
#[cfg(test)]
use crate::voice::noise_for;

pub const MODE: &str = "POCSAG";
pub const RATES: [f64; 3] = [512.0, 1200.0, 2400.0];
pub const SYNC: u32 = 0x7CD2_15D8;
pub const IDLE: u32 = 0x7A89_C197;
const BATCH_BITS: usize = 32 * 17;
const SYNC_MATCH: f32 = 0.8;
/// Where the next batch must start, a looser match is enough.
const FOLLOW_MATCH: f32 = 0.6;
const LEAST_GOOD: usize = 14;

/// One batch: its start (seconds into the stream) and its 16 words, as put right; None where a word failed.
#[derive(Clone, Debug)]
pub struct Batch {
    pub t: f64,
    pub words: Vec<Option<u32>>,
    /// Its bits where they were read, in levels (±1), for the picture.
    pub levels: Vec<f32>,
}

fn pattern(word: u32) -> Vec<f32> {
    (0..32).rev().map(|i| if word >> i & 1 == 1 { 1.0 } else { -1.0 }).collect()
}

/// The batches in FM audio at `rate`, sent at `baud` bit/s.
pub fn batches(audio: &[f32], rate: f64, baud: f64) -> Vec<Batch> {
    let sps = rate / baud;
    let n = sps.round().max(1.0) as usize;
    let mut track = Track::with_symbols(rate, baud, vec![1.0 / n as f32; n]);
    track.push(audio);
    let sync = pattern(SYNC);
    let code = Bch::new();
    let span = BATCH_BITS as f64 * sps;
    let end = track.end() - span - 2.0;
    let mut out = Vec::new();
    let (mut from, mut next) = (0.0, None::<(f64, f32)>);
    loop {
        let followed = next.take().filter(|(p, _)| *p < end).and_then(|(p, sign)| {
            let (q, fit) = track.settle(p, &sync);
            (fit.score * sign >= FOLLOW_MATCH).then_some((q, fit))
        });
        let Some((pos, fit)) = followed.or_else(|| track.hunt(from, end, &sync, SYNC_MATCH)) else { break };
        let words: Vec<Option<u32>> = (0..16)
            .map(|k| {
                let at = pos + (32 + 32 * k) as f64 * sps;
                let w = (0..32).fold(0u32, |w, j| (w << 1) | (track.symbol(at + j as f64 * sps, &fit) > 0.0) as u32);
                // a steady tone reads as all zeros or all ones, which the code lets through but no network sends
                code.correct(w).filter(|w| *w != 0 && *w != !0)
            })
            .collect();
        if words.iter().flatten().count() >= LEAST_GOOD {
            out.push(Batch { t: track.seconds(pos), words, levels: track.levels(pos, BATCH_BITS, &fit) });
            next = Some((pos + span, fit.score.signum()));
            from = pos + span - sps;
        } else {
            from = pos + sps;
        }
    }
    out
}

/// The pages in batches of one transmitter. A message runs on into the next words, and batches, until another address
/// or an idle word comes.
pub fn pages(batches: &[Batch], baud: f64) -> Vec<Page> {
    let mut out = Vec::new();
    let mut open: Option<(u64, u32, usize)> = None;
    let close = |open: &mut Option<(u64, u32, usize)>, out: &mut Vec<Page>| {
        if let Some((to, function, words)) = open.take() {
            let kind = match (words, function) {
                (0, _) => Kind::Tone,
                (_, 0) => Kind::Numeric,
                (_, 3) => Kind::Alpha,
                _ => Kind::Other,
            };
            out.push(Page { to, kind });
        }
    };
    let batch_s = BATCH_BITS as f64 / baud;
    let mut last_t = f64::NEG_INFINITY;
    for b in batches {
        if b.t - last_t > 1.5 * batch_s {
            close(&mut open, &mut out);
        }
        last_t = b.t;
        for (k, w) in b.words.iter().enumerate() {
            match *w {
                None => {}
                Some(IDLE) => close(&mut open, &mut out),
                Some(w) if w >> 31 == 0 => {
                    close(&mut open, &mut out);
                    let capcode = ((w >> 13) & 0x3_FFFF) << 3 | (k as u32 / 2);
                    open = Some((capcode as u64, (w >> 11) & 3, 0));
                }
                Some(_) => {
                    if let Some(o) = open.as_mut() {
                        o.2 += 1;
                    }
                }
            }
        }
    }
    close(&mut open, &mut out);
    out
}

// ---------- synthesis (tests and the demo) ----------

/// A page to send: the capcode (its lowest three bits pick the frame), the function bits and how many message words.
#[derive(Clone, Copy, Debug)]
pub struct Sent {
    pub address: u32,
    pub function: u32,
    pub words: usize,
}

/// The words of a transmission after its preamble, in batches of 17 with the sync word first.
fn words_of(pages: &[Sent], g: &mut Lcg) -> Vec<u32> {
    let mut slots: Vec<u32> = Vec::new();
    for p in pages {
        let frame = (p.address & 7) as usize;
        // the address waits for its frame, in a batch of its own
        while slots.len() % 16 / 2 != frame {
            slots.push(IDLE);
        }
        slots.push(bch_encode((p.address >> 3 & 0x3_FFFF) << 2 | p.function & 3));
        for _ in 0..p.words {
            slots.push(bch_encode(1 << 20 | (0..20).fold(0, |v, _| v << 1 | g.bit() as u32)));
        }
    }
    slots.push(IDLE);
    while slots.len() % 16 != 0 {
        slots.push(IDLE);
    }
    slots.chunks(16).flat_map(|b| std::iter::once(SYNC).chain(b.iter().copied())).collect()
}

/// A transmission of `pages` at `baud`, a binary one sent as the lower frequency.
pub(crate) fn synth(pages: &[Sent], baud: f64, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    let mut bits: Vec<u8> = (0..576).map(|i| (i % 2 == 0) as u8).collect();
    for w in words_of(pages, g) {
        bits.extend((0..32).rev().map(|i| (w >> i & 1) as u8));
    }
    let levels: Vec<f32> = bits.iter().map(|&b| if b == 1 { -1.0 } else { 1.0 }).collect();
    fsk(baud, &levels, 4500.0, air, g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pager::report;

    fn pages_of(n: u32, seed: u32) -> Vec<Sent> {
        (0..n).map(|k| Sent { address: 0x2_3000 + 13 * k + seed, function: k % 4, words: (k as usize * 3) % 5 }).collect()
    }

    #[test]
    fn every_rate_with_noise_offset_and_drift() {
        for (baud, fs, n) in [(512.0, 240_000.0, 6), (1200.0, 2_280_000.0, 12), (2400.0, 4_560_000.0, 12)] {
            for drift in [-80.0, 80.0] {
                let sent = pages_of(n, baud as u32);
                let bits = 576 + 32 * words_of(&sent, &mut Lcg(0)).len();
                let seconds = 0.1 + bits as f64 / baud + 0.1;
                let air = Air { seconds, fs, offset_hz: 0.09 * fs + 1200.0, noise: noise_for(14.0, 0.09, 12.5e3, fs), drift_ppm: drift, start_s: 0.1 };
                let x = synth(&sent, baud, &air, &mut Lcg(baud as u64));
                let s = report(&x, fs, 0.09 * fs).expect("a network");
                assert_eq!((s.protocols.as_slice(), s.rates.as_slice()), ([MODE].as_slice(), [baud as u32].as_slice()), "{baud} {s:?}");
                assert_eq!((s.pages, s.receivers), (n, n), "{baud} {drift} {s:?}");
                let want = |k: Kind| sent.iter().filter(|p| kind_of(p) == k).count() as u32;
                assert_eq!((s.tone, s.numeric, s.alpha, s.other), (want(Kind::Tone), want(Kind::Numeric), want(Kind::Alpha), want(Kind::Other)), "{baud} {s:?}");
            }
        }
    }

    fn kind_of(p: &Sent) -> Kind {
        match (p.words, p.function) {
            (0, _) => Kind::Tone,
            (_, 0) => Kind::Numeric,
            (_, 3) => Kind::Alpha,
            _ => Kind::Other,
        }
    }

    #[test]
    fn the_same_receiver_is_counted_once() {
        let fs = 240_000.0;
        let one = Sent { address: 0x1_2345, function: 3, words: 2 };
        // each in a batch of its own, since they share a frame
        let air = Air { seconds: 3.0, fs, offset_hz: -15e3, noise: 0.05, drift_ppm: 0.0, start_s: 0.05 };
        let x = synth(&[one; 5], 1200.0, &air, &mut Lcg(2));
        let s = report(&x, fs, -15e3).expect("a network");
        assert_eq!((s.pages, s.receivers, s.alpha), (5, 1, 5), "{s:?}");
    }

    #[test]
    fn upside_down_too() {
        let fs = 240_000.0;
        let air = Air { seconds: 2.0, fs, offset_hz: 0.0, noise: 0.05, drift_ppm: 0.0, start_s: 0.05 };
        let x = synth(&pages_of(8, 1), 1200.0, &air, &mut Lcg(2));
        let pages = |x: &[Complex32]| report(x, fs, 0.0).map(|s| s.pages);
        let turned: Vec<Complex32> = x.iter().map(|v| v.conj()).collect();
        assert!(pages(&x).is_some_and(|n| n >= 3) && pages(&turned) == pages(&x));
    }
}
