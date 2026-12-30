//! SAME: the bursts of data before a spoken warning on the weather radio of North America and on its broadcast stations
//! (the Emergency Alert System). They say what is coming, where, and until when. After 47 CFR 11.31.
//!
//! Sound of two tones, 2083.3 Hz for a one and 1562.5 Hz for a nought, 520.83 bit/s, so a bit is four or three whole
//! waves. Sixteen bytes of 0xAB, then text, the lowest bit of a character first, its eighth bit nothing. All of it is
//! sent three times, a second apart, and there is no checksum.
//!
//! The way in is the sound of whatever is being listened to. The strengths of the two tones over a bit are compared eight
//! times a bit, the last bytes of the preamble with the first four letters give the place, and the copies are added up
//! before their bits are decided. One copy alone is not believed: at least two have to say the same.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use rustfft::num_complex::Complex32;
use serde::Serialize;

pub const BAUD: f64 = 3125.0 / 6.0;
const MARK_HZ: f64 = 4.0 * BAUD;
const SPACE_HZ: f64 = 3.0 * BAUD;
const PREAMBLE: u8 = 0xAB;

/// How many times a bit the tones are compared.
const STEPS: usize = 8;
/// Bits of the preamble and of "ZCZC" that have to be there, and how many of them.
const KNOWN: usize = 64;
const GOOD: usize = 60;
/// The longest header: 31 places.
const MOST_BITS: usize = 8 * (4 + 4 + 4 + 31 * 7 + 5 + 8 + 9 + 1);
/// Bits that the sound is judged over, a crackle among them, and how much one tone has to outdo the other: noise gives
/// less than 0.4.
const JUDGED: usize = 64;
const CLEAR: f32 = 0.55;
/// The copies of one header begin within this many seconds of the last one's end.
const APART_S: f64 = 4.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Alert {
    /// "WXR" the weather service, "CIV" the authorities, "EAS" a broadcaster, "PEP" the president's network.
    pub originator: String,
    /// "TOR" a tornado warning, "RWT" the weekly test.
    pub event: String,
    /// "PSSCCC": the part of a county, the state, the county (000: all of it).
    pub places: Vec<String>,
    /// How long it holds from when it was sent, min.
    pub minutes: u32,
    /// When it was sent, UTC: the day of the year from 1, the hour, the minute.
    pub day: u16,
    pub hour: u8,
    pub minute: u8,
    pub station: String,
}

/// The mean of a tone over a bit, moving with the samples.
struct Tone {
    turn: Complex32,
    phase: Complex32,
    held: VecDeque<Complex32>,
    sum: Complex32,
}

impl Tone {
    fn new(fs: f64, hz: f64) -> Self {
        let n = (fs / BAUD).round().max(1.0) as usize;
        let turn = Complex32::from_polar(1.0, (-TAU * hz / fs) as f32);
        Self { turn, phase: Complex32::new(1.0, 0.0), held: VecDeque::from(vec![Complex32::default(); n]), sum: Complex32::default() }
    }

    fn push(&mut self, v: f32) {
        let x = self.phase * v;
        self.phase *= self.turn;
        self.sum += x - self.held.pop_front().unwrap_or_default();
        self.held.push_back(x);
    }

    /// Takes the rounding out of the phase and the sum, once in a while.
    fn settle(&mut self) {
        self.phase /= self.phase.norm().max(1e-9);
        self.sum = self.held.iter().sum();
    }
}

struct Burst {
    /// The step in `soft` that the next bit is at, and how the bits lean to the sooner or the later one.
    next: f64,
    lean: f32,
    bits: Vec<f32>,
}

pub struct Decoder {
    mark: Tone,
    space: Tone,
    /// Samples between two comparisons, and how far the next one is.
    every: f64,
    due: f64,
    /// The comparisons, -1 for a nought to 1 for a one, `from` the number of the first one kept.
    soft: VecDeque<f32>,
    from: usize,
    burst: Option<Burst>,
    /// The copies so far, and when the last one ended, in comparisons.
    copies: Vec<Vec<f32>>,
    ended: usize,
    told: bool,
    known: [f32; KNOWN],
    out: Vec<Alert>,
}

fn bits_of(bytes: &[u8]) -> impl Iterator<Item = bool> + '_ {
    bytes.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1 != 0))
}

impl Decoder {
    /// For sound at `fs`.
    pub fn new(fs: f64) -> Self {
        let mut known = [0.0; KNOWN];
        let start = [PREAMBLE, PREAMBLE, PREAMBLE, PREAMBLE, b'Z', b'C', b'Z', b'C'];
        known.iter_mut().zip(bits_of(&start)).for_each(|(k, b)| *k = if b { 1.0 } else { -1.0 });
        Self {
            mark: Tone::new(fs, MARK_HZ),
            space: Tone::new(fs, SPACE_HZ),
            every: fs / BAUD / STEPS as f64,
            due: 0.0,
            soft: VecDeque::new(),
            from: 0,
            burst: None,
            copies: Vec::new(),
            ended: 0,
            told: false,
            known,
            out: Vec::new(),
        }
    }

    /// Sound in, the alerts whose header came whole out.
    pub fn push(&mut self, sound: &[f32]) -> Vec<Alert> {
        self.mark.settle();
        self.space.settle();
        for &v in sound {
            // a gap in the sound says nothing
            let v = if v.is_finite() { v } else { 0.0 };
            self.mark.push(v);
            self.space.push(v);
            self.due -= 1.0;
            if self.due <= 0.0 {
                self.due += self.every;
                let (m, s) = (self.mark.sum.norm(), self.space.sum.norm());
                self.soft.push_back(if m + s > 1e-6 { (m - s) / (m + s) } else { 0.0 });
                self.step();
            }
        }
        std::mem::take(&mut self.out)
    }

    fn at(&self, step: usize) -> f32 {
        step.checked_sub(self.from).and_then(|i| self.soft.get(i)).copied().unwrap_or(0.0)
    }

    /// One more comparison came.
    fn step(&mut self) {
        let now = self.from + self.soft.len() - 1;
        if let Some(mut b) = self.burst.take() {
            // the comparison after the bit's own has to be there too
            if b.next.round() as usize + 1 <= now {
                let i = b.next.round() as usize;
                let v = self.at(i);
                // a bit whose neighbour differs is stronger towards its middle
                let (sooner, later) = (self.at(i - 1) * v.signum(), self.at(i + 1) * v.signum());
                b.lean = 0.95 * b.lean + 0.05 * (later - sooner);
                b.next += STEPS as f64 + (b.lean as f64).clamp(-0.3, 0.3) * 0.5;
                b.bits.push(v);
                let n = b.bits.len();
                let clear = n < JUDGED || b.bits[n - JUDGED..].iter().map(|v| v.abs()).sum::<f32>() / JUDGED as f32 > CLEAR;
                if clear && n < MOST_BITS && !whole(&b.bits) {
                    self.burst = Some(b);
                } else {
                    self.close(b.bits, now);
                }
            } else {
                self.burst = Some(b);
            }
        } else if now >= self.from + (KNOWN - 1) * STEPS + 1 {
            // where the known bits fit best: here, unless they fit better a step later
            let fit = |end: usize| {
                let v = |k: usize| self.at(end - (KNOWN - 1 - k) * STEPS) * self.known[k];
                ((0..KNOWN).filter(|&k| v(k) > 0.0).count(), (0..KNOWN).map(v).sum::<f32>())
            };
            let (here, next) = (fit(now - 1), fit(now));
            if here.0 >= GOOD && here.1 > next.1 && here.1 > CLEAR * KNOWN as f32 {
                self.burst = Some(Burst { next: (now - 1 + STEPS) as f64, lean: 0.0, bits: Vec::new() });
            }
        }
        // enough for the known bits, or for the neighbours of the next one
        let keep = KNOWN * STEPS + 2;
        while self.soft.len() > keep {
            self.soft.pop_front();
            self.from += 1;
        }
    }

    /// A copy has ended: with the ones before it, does it say anything?
    fn close(&mut self, bits: Vec<f32>, now: usize) {
        if (now - self.ended) as f64 > (APART_S + bits.len() as f64 / BAUD) * BAUD * STEPS as f64 {
            self.copies.clear();
            self.told = false;
        }
        self.ended = now;
        self.copies.push(bits);
        if self.told || self.copies.len() < 2 {
            return;
        }
        let len = self.copies.iter().map(Vec::len).max().unwrap_or(0);
        let sum: Vec<f32> = (0..len).map(|i| self.copies.iter().filter_map(|c| c.get(i)).sum()).collect();
        let Some((alert, used)) = parse(&text(&sum)) else { return };
        // two copies on their own say nearly the same
        let agree = |c: &&Vec<f32>| c.len() >= used && (0..used).filter(|&i| (c[i] > 0.0) != (sum[i] > 0.0)).count() * 25 <= used;
        if self.copies.iter().filter(agree).count() >= 2 {
            self.told = true;
            self.out.push(alert);
        }
    }
}

fn text(bits: &[f32]) -> Vec<u8> {
    bits.chunks_exact(8).map(|c| (0..7).fold(0, |v, i| v | ((c[i] > 0.0) as u8) << i)).collect()
}

/// The header is at its end: the third dash after the plus.
fn whole(bits: &[f32]) -> bool {
    if bits.len() % 8 != 0 {
        return false;
    }
    let t = text(bits);
    t.last() == Some(&b'-') && t.iter().position(|&c| c == b'+').is_some_and(|p| t[p..].iter().filter(|&&c| c == b'-').count() == 3)
}

/// "-WXR-TOR-039173-039051+0030-1591829-KCLE/NWS-", after "ZCZC", and how many bits of it there are.
fn parse(t: &[u8]) -> Option<(Alert, usize)> {
    let plus = t.iter().position(|&c| c == b'+')?;
    let end = plus + t[plus..].iter().enumerate().filter(|(_, c)| **c == b'-').nth(2)?.0;
    let s = std::str::from_utf8(&t[..end]).ok()?;
    let (what, when) = (s.get(..plus)?.strip_prefix('-')?, s.get(plus + 1..)?);
    let digits = |s: &str, n: usize| (s.len() == n && s.bytes().all(|c| c.is_ascii_digit())).then(|| s.parse::<u32>().ok()).flatten();
    let code = |s: &str| (s.len() == 3 && s.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())).then(|| s.to_string());
    let mut parts = what.split('-');
    let (originator, event) = (code(parts.next()?)?, code(parts.next()?)?);
    let places = parts.map(|p| digits(p, 6).map(|_| p.to_string())).collect::<Option<Vec<_>>>().filter(|p| (1..=31).contains(&p.len()))?;
    let mut parts = when.splitn(3, '-');
    let long = digits(parts.next()?, 4)?;
    let sent = digits(parts.next()?, 7)?;
    let (day, hour, minute) = ((sent / 10_000) as u16, (sent / 100 % 100) as u8, (sent % 100) as u8);
    let station = parts.next()?;
    if !(1..=366).contains(&day) || hour > 23 || minute > 59 || long % 100 > 59 || station.len() > 8 || !station.bytes().all(|c| c.is_ascii_graphic() || c == b' ') {
        return None;
    }
    let alert = Alert { originator, event, places, minutes: long / 100 * 60 + long % 100, day, hour, minute, station: station.trim().to_string() };
    Some((alert, 8 * (end + 1)))
}

pub mod synth {
    use super::*;

    /// The sound of a header, `copies` times with a second between, at `fs`; `fast`: how much faster than it should be.
    pub fn sound(fs: f64, header: &str, copies: usize, fast: f64) -> Vec<f32> {
        let mut out = vec![0.0; (0.3 * fs) as usize];
        let bytes = [&[PREAMBLE; 16][..], header.as_bytes()].concat();
        for _ in 0..copies {
            let (mut phase, mut t) = (0.0f64, 0.0);
            for b in bits_of(&bytes) {
                t += fs / BAUD / fast;
                while t >= 1.0 {
                    t -= 1.0;
                    phase += TAU * if b { MARK_HZ } else { SPACE_HZ } * fast / fs;
                    out.push(0.5 * phase.sin() as f32);
                }
            }
            out.resize(out.len() + fs as usize, 0.0);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "ZCZC-WXR-TOR-039173-039051-139069+0030-1591829-KXYZ/NWS-";

    fn noise(st: &mut u64) -> f32 {
        *st ^= *st << 13;
        *st ^= *st >> 7;
        *st ^= *st << 17;
        (*st >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }

    fn hear(fs: f64, sound: &[f32]) -> Vec<Alert> {
        let mut d = Decoder::new(fs);
        sound.chunks(1111).flat_map(|c| d.push(c)).collect()
    }

    #[test]
    fn a_header_is_read_once_at_any_rate() {
        for fs in [22_050.0, 32_000.0, 47_500.0] {
            let got = hear(fs, &synth::sound(fs, HEADER, 3, 1.0));
            assert_eq!(got.len(), 1, "{fs}");
            let a = &got[0];
            assert_eq!((a.originator.as_str(), a.event.as_str(), a.minutes, a.day, a.hour, a.minute), ("WXR", "TOR", 30, 159, 18, 29));
            assert_eq!((a.places.join(" "), a.station.as_str()), ("039173 039051 139069".to_string(), "KXYZ/NWS"));
        }
    }

    #[test]
    fn noise_and_a_clock_that_is_off_do_not_stop_it() {
        for (seed, fast) in [(1u64, 1.0), (2, 1.002), (3, 0.998)] {
            let mut st = seed * 0x9E37_79B9;
            let s: Vec<f32> = synth::sound(24_000.0, HEADER, 3, fast).iter().map(|v| v * 0.6 + 0.35 * noise(&mut st)).collect();
            assert_eq!(hear(24_000.0, &s).first().map(|a| a.event.clone()), Some("TOR".into()), "{fast}");
        }
    }

    #[test]
    fn a_copy_that_was_damaged_is_made_good_by_the_others() {
        let fs = 24_000.0;
        let mut s = synth::sound(fs, HEADER, 3, 1.0);
        // 40 ms gone from the first copy and, elsewhere, from the second
        for at in [0.75, 2.75] {
            let i = (at * fs) as usize;
            s[i..i + (0.04 * fs) as usize].fill(0.0);
        }
        assert_eq!(hear(fs, &s).first().map(|a| a.places.len()), Some(3));
        assert!(hear(fs, &synth::sound(fs, HEADER, 1, 1.0)).is_empty(), "one copy is no proof");
    }

    #[test]
    fn it_comes_through_the_receiver_of_weather_radio() {
        use crate::receiver::{Mode, Receiver, Squelch};
        let (fs, offset, mut phase, mut st) = (240e3, 30e3, 0.0f64, 11u64);
        let iq: Vec<Complex32> = synth::sound(fs, HEADER, 3, 1.0)
            .iter()
            .map(|v| {
                phase = (phase + TAU * (offset + 300.0 + 8000.0 * *v as f64) / fs) % TAU;
                Complex32::from_polar(0.3, phase as f32) + Complex32::new(noise(&mut st), noise(&mut st)) * 0.2
            })
            .collect();
        let mut rx = Receiver::new(fs, offset, Mode::Nfm, 12_500.0, Squelch::Auto);
        let mut d = Decoder::new(rx.audio_rate);
        let got: Vec<Alert> = iq.chunks(24_000).flat_map(|c| d.push(&rx.process(c))).collect();
        assert_eq!(got.iter().map(|a| a.event.as_str()).collect::<Vec<_>>(), ["TOR"]);
    }

    #[test]
    fn two_alerts_in_a_row_are_two() {
        let fs = 24_000.0;
        let other = "ZCZC-CIV-CEM-048000+0100-3650001-KXYZ/TV -";
        let s = [synth::sound(fs, HEADER, 3, 1.0), vec![0.0; 6 * fs as usize], synth::sound(fs, other, 3, 1.0)].concat();
        let got = hear(fs, &s);
        assert_eq!(got.iter().map(|a| a.event.as_str()).collect::<Vec<_>>(), ["TOR", "CEM"]);
        assert_eq!((got[1].minutes, got[1].station.as_str()), (60, "KXYZ/TV"));
    }

    #[test]
    fn noise_speech_and_the_end_mark_are_no_alert() {
        let mut st = 7u64;
        let fs = 24_000.0;
        let hiss: Vec<f32> = (0..(60.0 * fs) as usize).map(|_| noise(&mut st)).collect();
        assert!(hear(fs, &hiss).is_empty());
        assert!(hear(fs, &synth::sound(fs, "NNNN", 3, 1.0)).is_empty());
        for bad in ["ZCZC-WXR-TOR-03917+0030-1591829-KXYZ/NWS-", "ZCZC-WXR-TOR-039173+0030-3991829-KXYZ/NWS-", "ZCZC-WXR-TOR+0030-1591829-KXYZ/NWS-"] {
            assert!(hear(fs, &synth::sound(fs, bad, 3, 1.0)).is_empty(), "{bad}");
        }
    }
}
