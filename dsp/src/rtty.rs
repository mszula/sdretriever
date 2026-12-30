//! Radioteletype (RTTY) in the sound of what is being listened to in SSB or CW: the weather of the German weather service
//! for ships, and radio amateurs. Two tones, one at a time, spell letters of five bits (ITA2, ITU-T S.1), each after a
//! start bit in the lower state (space) and before a stop bit or more in the upper one (mark).
//!
//! Stations differ in how far apart the tones are, in which of them is the mark, and in speed, and a sideband may turn them
//! round. So nothing is taken for granted: two lines as far apart as one of the usual shifts are looked for, and read at
//! each speed and either way round, until letters with their start and stop bits come out one after another.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use rustfft::FftPlanner;
use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::filter::{RealDecimator, lowpass};

/// Radio amateurs, weather and press services, and the faster of the latter.
const BAUDS: [f64; 3] = [45.45, 50.0, 75.0];
/// Amateurs 170 Hz, services 85 on long waves, 425, 450 and 850 on short ones.
const SHIFTS_HZ: [f64; 5] = [85.0, 170.0, 425.0, 450.0, 850.0];
/// The sound is brought down to about this, and has its tones between these.
const RATE: f64 = 8_000.0;
const LOWEST_HZ: f64 = 200.0;
const HIGHEST_HZ: f64 = 3_000.0;
/// The two tones are compared about this many times a second.
const STEPS_A_SECOND: f64 = 1_000.0;
/// What is kept for a station that is found later, and how often one is looked for.
const KEPT_S: f64 = 8.0;
const LOOK_S: f64 = 2.0;
/// Waves in a spectrum, and how much stronger than the middle of the band a tone is.
const FFT: usize = 1024;
const STRONG: f64 = 5.0;
/// Letters that have to be there to believe in a station, how many of them whole, and how alike their bits are: the weakest
/// against the mean. Noise gives 0.15.
const LETTERS: usize = 16;
const WHOLE: f64 = 0.9;
const ALIKE: f64 = 0.7;
/// The last letters say how good a station is. They have to differ: the lines of a picture, Morse and other keying may look
/// like one letter again and again.
const LAST: usize = 24;
const DIFFERENT: usize = 6;
/// How much weaker one tone may be than the other, in power. What keying leaves beside a tone is weaker yet.
const WEAKER: f64 = 0.02;
/// A letter is not clear below this.
const CLEAR: f64 = 0.12;
/// A station is lost when this few of the last letters are whole or alike, or when none has come for so long.
const FADED: f64 = 0.7;
const FADED_ALIKE: f64 = 0.25;
const IDLE_S: f64 = 6.0;
/// After this long without a letter the text is over, and at this length another one begins.
const OVER_S: f64 = 20.0;
const LONGEST: usize = 6_000;

const LETTER: [char; 32] = [
    '\0', 'E', '\n', 'A', ' ', 'S', 'I', 'U', '\r', 'D', 'R', 'J', 'N', 'F', 'C', 'K', 'T', 'Z', 'L', 'W', 'H', 'Y', 'P', 'Q', 'O', 'B', 'G', '\0', 'M', 'X', 'V', '\0',
];
const FIGURE: [char; 32] = [
    '\0', '3', '\n', '-', ' ', '\'', '8', '7', '\r', '\0', '4', '\0', ',', '!', ':', '(', '5', '+', ')', '2', '£', '6', '0', '1', '9', '?', '&', '\0', '.', '/', '=', '\0',
];
const TO_FIGURES: u8 = 27;
const TO_LETTERS: u8 = 31;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Text {
    pub id: u32,
    pub baud: f64,
    /// How far apart its tones are, by the usual number, and the middle between them in the sound.
    pub shift_hz: f64,
    pub middle_hz: f64,
    /// `*` for a letter that was not clear.
    pub text: String,
    pub lost: u32,
    /// How long ago it began.
    pub age_s: f64,
    /// More may come.
    pub open: bool,
}

#[derive(Clone, Copy, Debug)]
struct Keying {
    mark_hz: f64,
    space_hz: f64,
    baud: f64,
}

/// The strength of a tone over the last bit.
struct Tone {
    turn: Complex64,
    phase: Complex64,
    held: VecDeque<Complex64>,
    sum: Complex64,
    /// How strong it is when it is there.
    peak: f64,
}

impl Tone {
    fn new(hz: f64, rate: f64, baud: f64) -> Tone {
        let long = (rate / baud).round() as usize;
        Tone { turn: Complex64::from_polar(1.0, -TAU * hz / rate), phase: Complex64::new(1.0, 0.0), held: vec![Complex64::default(); long].into(), sum: Complex64::default(), peak: 0.0 }
    }

    fn push(&mut self, v: f64) {
        self.phase *= self.turn;
        let x = v * self.phase;
        self.held.push_back(x);
        self.sum += x - self.held.pop_front().unwrap_or_default();
    }
}

/// A letter as it was read.
struct Letter {
    code: u8,
    whole: bool,
    alike: f64,
}

/// Follows one station.
struct Reader {
    keying: Keying,
    mark: Tone,
    space: Tone,
    every: usize,
    n: usize,
    fade: f64,
    /// Mark against space, `per_bit` a bit, and where the next letter is looked for.
    keyed: Vec<f64>,
    per_bit: f64,
    at: f64,
    /// Where a letter follows the one before without a pause.
    next: Option<f64>,
    /// Whole and alike, for the last letters; the steps since the last one.
    letters: VecDeque<(bool, f64)>,
    idle: f64,
}

impl Reader {
    fn new(keying: Keying, rate: f64) -> Reader {
        let every = (rate / STEPS_A_SECOND).round().max(1.0) as usize;
        let steps = rate / every as f64;
        Reader {
            keying, mark: Tone::new(keying.mark_hz, rate, keying.baud), space: Tone::new(keying.space_hz, rate, keying.baud), every, n: 0,
            fade: (-1.0 / steps).exp(), keyed: Vec::new(), per_bit: steps / keying.baud, at: 1.0, next: None, letters: VecDeque::new(), idle: 0.0,
        }
    }

    fn push(&mut self, sound: &[f32]) -> Vec<Letter> {
        for &v in sound {
            self.mark.push(v as f64);
            self.space.push(v as f64);
            self.n += 1;
            if self.n % self.every == 0 {
                let [m, s] = [&mut self.mark, &mut self.space].map(|t| {
                    let v = t.sum.norm();
                    t.peak = v.max(t.peak * self.fade);
                    v
                });
                // half way between the two, also while one of them fades
                self.keyed.push(m - s - (self.mark.peak - self.space.peak) / 2.0);
            }
        }
        let mut out = Vec::new();
        while let Some(letter) = self.letter() {
            self.letters.push_back((letter.whole, letter.alike));
            if self.letters.len() > LAST {
                self.letters.pop_front();
            }
            self.idle = 0.0;
            out.push(letter);
        }
        let gone = (self.at as usize).saturating_sub(2);
        self.keyed.drain(..gone);
        self.at -= gone as f64;
        self.next = self.next.map(|n| n - gone as f64);
        out
    }

    fn value(&self, t: f64) -> f64 {
        let i = t as usize;
        self.keyed[i] + (self.keyed[i + 1] - self.keyed[i]) * t.fract()
    }

    /// The next letter that is there from its start to its stop.
    fn letter(&mut self) -> Option<Letter> {
        let bit = self.per_bit;
        loop {
            if self.at + 8.0 * bit + 2.0 > self.keyed.len() as f64 {
                return None;
            }
            // a start begins where mark turns to space, or where the letter before says
            let i = self.at as usize;
            let (a, b) = (self.keyed[i], self.keyed[i + 1]);
            let edge = if a > 0.0 && b <= 0.0 { Some(i as f64 + a / (a - b)) } else { None };
            let due = self.next.filter(|&n| self.at >= n + 0.3 * bit);
            let Some(start) = edge.or(due) else {
                self.at += 1.0;
                self.idle += 1.0;
                continue;
            };
            self.next = None;
            let v: Vec<f64> = (0..7).map(|k| self.value(start + (k as f64 + 0.5) * bit)).collect();
            if v[0] >= 0.0 {
                self.at = self.at.max(start) + 1.0;
                continue;
            }
            let mean = v.iter().map(|x| x.abs()).sum::<f64>() / 7.0;
            let least = v.iter().map(|x| x.abs()).fold(f64::MAX, f64::min);
            let code = (0..5).fold(0, |c, k| c | u8::from(v[k + 1] > 0.0) << k);
            let whole = v[6] > 0.0;
            self.at = start + 6.6 * bit;
            // most stations stop for a bit and a half
            self.next = whole.then_some(start + 7.5 * bit);
            return Some(Letter { code, whole, alike: least / mean.max(1e-12) });
        }
    }

    fn quality(&self) -> (f64, f64) {
        let n = self.letters.len().max(1) as f64;
        (self.letters.iter().filter(|l| l.0).count() as f64 / n, self.letters.iter().map(|l| l.1).sum::<f64>() / n)
    }
}

pub struct Decoder {
    low: RealDecimator,
    rate: f64,
    /// The latest sound, how many samples were before it, up to which it was read, and when a station was looked for.
    sound: Vec<f32>,
    gone: u64,
    read: u64,
    looked: u64,
    reader: Option<Reader>,
    figures: bool,
    text: Option<(Text, u64)>,
    /// The last letter's end, in samples.
    last: u64,
    done: VecDeque<Text>,
    next_id: u32,
}

impl Decoder {
    pub fn new(fs: f64) -> Decoder {
        let step = ((fs / RATE).round() as usize).max(1);
        let rate = fs / step as f64;
        Decoder {
            low: RealDecimator::new(lowpass(12 * step + 1, HIGHEST_HZ + 300.0, fs), step), rate,
            sound: Vec::new(), gone: 0, read: 0, looked: 0, reader: None, figures: false, text: None, last: 0, done: VecDeque::new(), next_id: 0,
        }
    }

    fn now(&self) -> u64 {
        self.gone + self.sound.len() as u64
    }

    pub fn push(&mut self, sound: &[f32]) {
        let begun = self.sound.len();
        self.low.process(sound, &mut self.sound);
        if let Some(mut r) = self.reader.take() {
            let letters = r.push(&self.sound[begun..]);
            self.read = self.now();
            self.write(&r, letters);
            let (whole, alike) = r.quality();
            let lost = (r.letters.len() >= LETTERS && (whole < FADED || alike < FADED_ALIKE)) || r.idle > IDLE_S * self.rate / r.every as f64;
            self.reader = (!lost).then_some(r);
        } else if (self.now() - self.looked) as f64 > LOOK_S * self.rate {
            self.looked = self.now();
            self.look();
        }
        if self.text.is_some() && (self.now() - self.last) as f64 > OVER_S * self.rate {
            self.end();
        }
        let extra = self.sound.len().saturating_sub((KEPT_S * self.rate) as usize);
        self.sound.drain(..extra);
        self.gone += extra as u64;
    }

    /// The text as it stands, or one that has ended.
    pub fn take(&mut self) -> Option<Text> {
        self.done.pop_front()
    }

    pub fn text(&self) -> Option<Text> {
        self.text.as_ref().map(|(t, began)| Text { age_s: (self.now() - began) as f64 / self.rate, text: t.text.trim().to_string(), ..t.clone() })
    }

    /// The listening is over: so is the text.
    pub fn end(&mut self) {
        let Some(t) = self.text() else { return };
        self.text = None;
        if !t.text.is_empty() {
            self.done.push_back(Text { open: false, ..t });
        }
    }

    fn write(&mut self, r: &Reader, letters: Vec<Letter>) {
        if !letters.is_empty() {
            self.last = self.now();
        }
        for l in letters {
            if self.text.is_none() {
                self.next_id += 1;
                let Keying { mark_hz, space_hz, baud } = r.keying;
                let apart = (mark_hz - space_hz).abs();
                let shift_hz = SHIFTS_HZ.into_iter().min_by(|a, b| (a - apart).abs().total_cmp(&(b - apart).abs())).unwrap_or(apart);
                let t = Text { id: self.next_id, baud, shift_hz, middle_hz: (mark_hz + space_hz) / 2.0, text: String::new(), lost: 0, age_s: 0.0, open: true };
                self.text = Some((t, self.now()));
            }
            let Some((t, _)) = &mut self.text else { return };
            if !l.whole || l.alike < CLEAR {
                t.text.push('*');
                t.lost += 1;
                continue;
            }
            match l.code {
                TO_FIGURES => self.figures = true,
                TO_LETTERS => self.figures = false,
                code => match (if self.figures { FIGURE } else { LETTER })[code as usize] {
                    '\0' | '\r' => {}
                    c => {
                        // radio amateurs go back to letters with every space
                        if c == ' ' && t.baud < 46.0 {
                            self.figures = false;
                        }
                        t.text.push(c);
                    }
                },
            }
            // services end a message like this
            if t.text.ends_with("NNNN") || (t.text.len() > LONGEST && t.text.ends_with([' ', '\n'])) {
                self.end();
            }
        }
    }

    /// Pairs of tones in the latest sound, the lower first.
    fn pairs(&self) -> Vec<(f64, f64)> {
        let fft = FftPlanner::new().plan_fft_forward(FFT);
        let from = self.sound.len().saturating_sub((4.0 * self.rate) as usize);
        let mut power = vec![0f64; FFT / 2];
        for part in self.sound[from..].windows(FFT).step_by(FFT / 2) {
            let mut x: Vec<Complex32> = part.iter().enumerate().map(|(i, v)| Complex32::new(v * (0.5 - 0.5 * (TAU * i as f64 / FFT as f64).cos()) as f32, 0.0)).collect();
            fft.process(&mut x);
            power.iter_mut().zip(&x).for_each(|(p, v)| *p += v.norm_sqr() as f64);
        }
        let bin = self.rate / FFT as f64;
        let near = (25.0 / bin).round() as usize;
        let wide: Vec<f64> = (0..power.len()).map(|i| power[i.saturating_sub(near)..(i + near + 1).min(power.len())].iter().sum()).collect();
        let (lo, hi) = ((LOWEST_HZ / bin) as usize, (HIGHEST_HZ / bin) as usize);
        let mut sorted = wide[lo..hi].to_vec();
        sorted.sort_by(f64::total_cmp);
        let floor = sorted[sorted.len() / 4];
        let centre = |i: usize| {
            let r = i.saturating_sub(near)..(i + near + 1).min(power.len());
            let all: f64 = power[r.clone()].iter().sum();
            r.map(|k| k as f64 * power[k]).sum::<f64>() / all * bin
        };
        let mut out: Vec<(f64, f64)> = Vec::new();
        for shift in SHIFTS_HZ {
            let apart = (shift / bin).round() as usize;
            let Some(i) = (lo..hi - apart).max_by(|&a, &b| wide[a].min(wide[a + apart]).total_cmp(&wide[b].min(wide[b + apart]))) else { continue };
            let (a, b) = (wide[i], wide[i + apart]);
            if a.min(b) > STRONG * floor && a.min(b) > WEAKER * a.max(b) {
                let pair = (centre(i), centre(i + apart));
                if !out.iter().any(|p| (p.0 - pair.0).abs() < 8.0 && (p.1 - pair.1).abs() < 8.0) {
                    out.push(pair);
                }
            }
        }
        out
    }

    fn look(&mut self) {
        if self.sound.len() < (3.0 * self.rate) as usize {
            return;
        }
        let from = (self.read.max(self.gone) - self.gone) as usize;
        let mut best: Option<(f64, Reader, Vec<Letter>)> = None;
        for (low, high) in self.pairs() {
            for baud in BAUDS {
                for (mark_hz, space_hz) in [(high, low), (low, high)] {
                    let mut r = Reader::new(Keying { mark_hz, space_hz, baud }, self.rate);
                    let letters = r.push(&self.sound[from..]);
                    let (whole, alike) = r.quality();
                    let last = &letters[letters.len().saturating_sub(LAST)..];
                    let different = (0..32).filter(|&c| last.iter().any(|l| l.code == c)).count();
                    if letters.len() >= LETTERS && different >= DIFFERENT && whole >= WHOLE && alike >= ALIKE && best.as_ref().is_none_or(|b| whole + alike > b.0) {
                        best = Some((whole + alike, r, letters));
                    }
                }
            }
        }
        if let Some((_, r, letters)) = best {
            self.read = self.now();
            self.write(&r, letters);
            self.reader = Some(r);
        }
    }
}

/// A station for the demo and the tests: its sound, one letter after another.
pub struct Sender {
    bits: Vec<bool>,
    baud: f64,
    mark_hz: f64,
    space_hz: f64,
    fs: f64,
    n: u64,
    phase: f64,
}

/// The bits of a text, with a bit and a half for a stop (in halves).
fn spelled(text: &str) -> Vec<bool> {
    let mut out = Vec::new();
    let mut figures = false;
    let mut put = |code: u8| {
        out.extend([false; 2]);
        (0..5).for_each(|k| out.extend([code >> k & 1 == 1; 2]));
        out.extend([true; 3]);
    };
    put(TO_LETTERS);
    for c in text.chars() {
        let find = |table: &[char; 32]| table.iter().position(|&x| x == c && x != '\0').map(|i| i as u8);
        let (letter, figure) = (find(&LETTER), find(&FIGURE));
        if letter.is_none() && figure.is_none() {
            continue;
        }
        if letter.is_none() != figures && (letter.is_none() || figure.is_none()) {
            figures = !figures;
            put(if figures { TO_FIGURES } else { TO_LETTERS });
        }
        if c == '\n' {
            put(8);
        }
        put(if figures { figure } else { letter }.unwrap());
    }
    out
}

impl Sender {
    /// The text again and again; the mark is `mark_hz`, in audio.
    pub fn new(text: &str, baud: f64, mark_hz: f64, space_hz: f64, fs: f64) -> Sender {
        Sender { bits: spelled(text), baud, mark_hz, space_hz, fs, n: 0, phase: 0.0 }
    }

    pub fn seconds(&self) -> f64 {
        self.bits.len() as f64 / 2.0 / self.baud
    }

    /// The angle of the next samples: a tone, or a carrier when `mark_hz` is one's place.
    pub fn next(&mut self, n: usize) -> Vec<f64> {
        (0..n)
            .map(|_| {
                let half = (self.n as f64 / self.fs * self.baud * 2.0) as usize % self.bits.len();
                self.n += 1;
                self.phase = (self.phase + TAU * if self.bits[half] { self.mark_hz } else { self.space_hz } / self.fs) % TAU;
                self.phase
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::{Rng, drift};
    use crate::receiver::{Mode, Receiver, Squelch};

    const FS: f64 = 24e3;
    const WEATHER: &str = "ZCZC 042\nMADE UP WEATHER SERVICE\nFORECAST TIL SATURDAY 18 UTC\nCENTRAL BALTIC: WEST 5 TO 6, SHIFTING NORTHWEST, GUSTS 8, SEA 2.5 METRES.\nLOW 987 NORTH SEA MOVING EAST\n12345 67890 23101\nNNNN\n";
    const AMATEUR: &str = "CQ CQ DE Q0TEST Q0TEST PSE K\nUR RST 599 NAME MAX\n";

    /// What is read of `seconds` of a station whose tones are `snr_db` over the noise in 3 kHz.
    fn heard(tx: &mut Sender, seconds: f64, snr_db: f32, chunk: usize, seed: u64) -> Vec<Text> {
        let mut d = Decoder::new(FS);
        let mut g = Rng(seed);
        let sigma = 0.3 * 10f32.powf(-snr_db / 20.0) / 2f32.sqrt() * (FS / 2.0 / 3e3).sqrt() as f32;
        let n = (seconds * FS) as usize;
        for _ in 0..n / chunk {
            let x: Vec<f32> = tx.next(chunk).iter().map(|p| 0.3 * p.sin() as f32 + sigma * g.gauss()).collect();
            d.push(&x);
        }
        d.end();
        std::iter::from_fn(|| d.take()).collect()
    }

    /// The share of the letters of `text` that `got` has right, going along both.
    fn right(text: &str, got: &str) -> f64 {
        // the longest common part, letter by letter
        let (a, b): (Vec<char>, Vec<char>) = (text.trim().chars().collect(), got.chars().collect());
        let mut row = vec![0; b.len() + 1];
        for x in &a {
            let mut corner = 0;
            for j in 0..b.len() {
                let above = row[j + 1];
                row[j + 1] = if *x == b[j] { corner + 1 } else { above.max(row[j]) };
                corner = above;
            }
        }
        row[b.len()] as f64 / a.len() as f64
    }

    #[test]
    fn the_code() {
        // ITU-T S.1: E is the first bit alone, T the last, letters shift all five; R and Y are each other's opposite
        assert_eq!((LETTER[1], LETTER[16], LETTER[10], LETTER[21]), ('E', 'T', 'R', 'Y'));
        assert_eq!((FIGURE[1], FIGURE[16], FIGURE[10], FIGURE[21]), ('3', '5', '4', '6'));
        // the upper row of a typewriter is the figures
        let row: String = "QWERTYUIOP".chars().map(|c| FIGURE[LETTER.iter().position(|&x| x == c).unwrap()]).collect();
        assert_eq!(row, "1234567890");
        assert_eq!(spelled("E").len(), 2 * 15);
    }

    #[test]
    fn a_weather_service_is_read_from_the_first_letter() {
        // either tone may be the mark, and it need not be where it should
        for (mark, space) in [(1275.0, 1725.0), (940.0, 490.0)] {
            let mut tx = Sender::new(WEATHER, 50.0, mark, space, FS);
            let all = tx.seconds();
            let got = heard(&mut tx, all + 0.3, 15.0, 2_400, 3);
            assert_eq!((got[0].text.as_str(), got[0].lost, got[0].open), (WEATHER.trim(), 0, false));
            assert_eq!((got[0].baud, got[0].shift_hz), (50.0, 450.0));
            assert!((got[0].middle_hz - (mark + space) / 2.0).abs() < 10.0, "{}", got[0].middle_hz);
        }
    }

    #[test]
    fn messages_end_and_begin() {
        let mut tx = Sender::new(WEATHER, 50.0, 1275.0, 1725.0, FS);
        let two = 2.0 * tx.seconds() + 0.5;
        let got = heard(&mut tx, two, 12.0, 7_001, 5);
        assert_eq!(got.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), [WEATHER.trim(); 2]);
    }

    #[test]
    fn an_amateur_through_the_receiver() {
        // 170 Hz, 45.45 bit/s; in the lower sideband the mark is above; Morse is heard 700 Hz above the dial
        let fs = 240e3;
        for (mode, mark, space) in [(Mode::Usb, 1_600.0, 1_430.0), (Mode::Lsb, -1_600.0, -1_430.0), (Mode::Cw, 760.0, 590.0)] {
            let mut tx = Sender::new(AMATEUR, 45.45, 30e3 + mark, 30e3 + space, fs);
            let x: Vec<Complex32> = tx.next((26.0 * fs) as usize).iter().map(|&p| Complex32::from_polar(0.2, p as f32)).collect();
            let mut x = drift(&x, 15.0);
            let mut g = Rng(7);
            x.iter_mut().for_each(|v| *v += Complex32::new(g.gauss(), g.gauss()) * 0.35);
            let mut rx = Receiver::new(fs, 30e3, mode, if mode == Mode::Cw { 500.0 } else { 2_700.0 }, Squelch::Off);
            let mut d = Decoder::new(rx.audio_rate);
            x.chunks(12_000).for_each(|c| d.push(&rx.process(c)));
            let t = d.text().unwrap_or_else(|| panic!("nothing in {mode:?}"));
            assert_eq!((t.baud, t.shift_hz), (45.45, 170.0));
            assert!(t.text.contains("CQ CQ DE Q0TEST Q0TEST PSE K\nUR RST 599 NAME MAX"), "{mode:?} {:?}", t.text);
        }
    }

    #[test]
    fn a_fade_is_one_text_with_a_gap() {
        let mut tx = Sender::new(WEATHER, 50.0, 1275.0, 1725.0, FS);
        let mut d = Decoder::new(FS);
        let mut g = Rng(2);
        for i in 0..320 {
            let level = if (120..200).contains(&i) { 0.0 } else { 0.3 };
            let x: Vec<f32> = tx.next(2_400).iter().map(|p| level * p.sin() as f32 + 0.05 * g.gauss()).collect();
            d.push(&x);
        }
        let t = d.text().unwrap();
        assert_eq!((t.id, d.take()), (1, None));
        assert!(t.text.starts_with("ZCZC 042\nMADE UP") && t.text.len() < WEATHER.len(), "{}", t.text);
    }

    #[test]
    fn nothing_from_noise_voices_or_other_data() {
        let noise = |seed: u64| {
            let mut g = Rng(seed);
            (0..(60.0 * FS) as usize).map(|_| 0.2 * g.gauss()).collect::<Vec<f32>>()
        };
        // a hiss with syllables, Morse at 700 Hz, and data of 100 bit/s without starts and stops
        let voice: Vec<f32> = (0..(60.0 * FS) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                let pitch = 130.0 + 25.0 * (TAU * 0.7 * t).sin();
                ((1..20).map(|k| (TAU * pitch * k as f64 * t).sin() / (1.0 + ((k as f64 * pitch - 700.0 - 400.0 * (TAU * 1.9 * t).sin()) / 200.0).powi(2))).sum::<f64>() * (TAU * 2.6 * t).sin().max(0.0)) as f32 * 0.2
            })
            .collect();
        let mut g = Rng(21);
        let keys: Vec<bool> = (0..6000).map(|_| g.gauss() > 0.0).collect();
        let morse: Vec<f32> = (0..(60.0 * FS) as usize).map(|i| if keys[(i as f64 / FS / 0.06) as usize] { (TAU * 700.0 * i as f64 / FS).sin() as f32 * 0.3 } else { 0.0 }).collect();
        let mut phase = 0f64;
        let data: Vec<f32> = (0..(60.0 * FS) as usize)
            .map(|i| {
                phase += TAU * if keys[(i as f64 / FS * 100.0) as usize] { 1615.0 } else { 1785.0 } / FS;
                phase.sin() as f32 * 0.3
            })
            .collect();
        for (name, x) in [("noise", noise(1)), ("more noise", noise(2)), ("voice", voice), ("Morse", morse), ("data", data)] {
            let mut d = Decoder::new(FS);
            for (k, c) in x.chunks(2_400).enumerate() {
                let hiss: Vec<f32> = c.iter().map(|v| v + 0.01 * g.gauss()).collect();
                d.push(&hiss);
                assert!(d.text().is_none(), "{name} at {} s: {:?}", k as f64 / 10.0, d.text());
            }
        }
    }

    #[test]
    fn nothing_from_pictures() {
        // black and white are two tones, and a line may last as long as some letters
        for name in ["Martin M1", "Robot 36", "PD120"] {
            let mode = crate::sstv::mode_of(name).unwrap();
            let sender = crate::sstv::Sender::new(mode, crate::sstv::view(mode.width, mode.height), 1.0);
            let every = sender.seconds() + 6.0;
            let mut tx = crate::sstv::Transmitter::new(sender, crate::sstv::Way::Usb, 96e3, 20e3, 1.0, every);
            let mut rx = Receiver::new(96e3, 20e3, Mode::Usb, 2_700.0, Squelch::Off);
            let mut d = Decoder::new(rx.audio_rate);
            for s in 0..150 {
                d.push(&rx.process(&tx.next(96_000)));
                assert!(d.text().is_none(), "{name} at {s} s: {:?}", d.text());
            }
        }
    }

    #[test]
    #[ignore = "how weak it may be, by hand"]
    fn how_weak() {
        for snr in [10.0, 6.0, 3.0, 1.0, 0.0, -1.0, -2.0, -4.0] {
            let mut tx = Sender::new(WEATHER, 50.0, 1275.0, 1725.0, FS);
            let all = tx.seconds();
            let got: String = heard(&mut tx, all + 0.5, snr, 2_400, 3).iter().map(|t| t.text.as_str()).collect();
            println!("{snr} dB: {:.0} %", 100.0 * right(WEATHER, &got));
        }
    }
}
