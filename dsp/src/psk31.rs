//! PSK31 in the sound of what is being listened to: radio amateurs who type to each other. One tone turns round for a 0 and
//! goes on for a 1, 31.25 times a second (62.5 in PSK63), and fades to nothing while it turns, so that it is hardly wider
//! than its speed. Letters have codes of different lengths (Varicode), with two zeros between them and none inside.
//!
//! Many stations fit in one sideband, so all of them are read at once. A station is found by the square of the sound, where
//! the turns are gone and a clear tone is left at twice the frequency, and by its symbols: they have to lie on one line, be
//! about as strong as each other, and turn round often enough. The phase comes from the symbols on both sides.

use std::collections::VecDeque;
use std::f64::consts::{PI, TAU};
use std::sync::LazyLock;

use rustfft::FftPlanner;
use rustfft::num_complex::{Complex32, Complex64};

use crate::filter::{ComplexDecimator, RealDecimator, lowpass};
use crate::written::{Pages, Text};

const BAUDS: [f64; 2] = [31.25, 62.5];
/// The sound is brought down to about this, and has its stations between these.
const RATE: f64 = 8_000.0;
const LOWEST_HZ: f64 = 200.0;
const HIGHEST_HZ: f64 = 3_000.0;
/// One station is brought down to this many times less.
const DOWN: usize = 16;
/// What is kept for a station that is found later, and how often one is looked for.
const KEPT_S: f64 = 8.0;
const LOOK_S: f64 = 2.0;
/// Samples in a spectrum; how wide a station is taken for in it, and how much stronger it is than what is around.
const FFT: usize = 2048;
const WIDE_HZ: f64 = 32.0;
const STRONG: f64 = 1.6;
/// So many stations at once, this far from each other, and so many places are tried at a time.
const STATIONS: usize = 8;
const APART_HZ: f64 = 25.0;
const TRIED: usize = 4;
/// How far a station may be from where the spectrum has it, how much of it is squared, so that its neighbours aren't, and how
/// clear the tone in the square is: noise gives 1.
const OFF_HZ: f64 = 25.0;
const ALONE_HZ: f64 = 40.0;
const CLEAR_TONE: f64 = 25.0;
/// Times in a symbol that are tried for its middle.
const TIMES: usize = 16;
/// Symbols on each side that say what the phase is.
const BESIDE: usize = 16;
/// How well symbols lie on two points: 1 in a clear signal, 0.32 in noise, about 0.5 at another speed or time. Letters are
/// read above the first, and a station begins with so many symbols above the second, at least so much of it turned round.
const GOOD: f64 = 0.55;
const FINE: f64 = 0.62;
const MANY: usize = 64;
const TURNED: f64 = 0.15;
/// How much worse the places halfway between symbols are, and how much weaker.
const KEYED: f64 = 0.15;
const FADES: f64 = 0.8;
const LONG_S: f64 = 2.0;
/// The last symbols say whether it is a station: on average they have to lie on two points as well as this. The sidebands of a tone that is keyed lie on one line too, but anywhere on it, which gives 0.64.
const SURE: f64 = 0.7;
const LONG: f64 = 64.0;
/// And the letters say whether it is text: together they have to be so many bits likelier in one than by chance.
const WRITTEN: f64 = 20.0;
/// What a letter that isn't clear, and a code that isn't a letter, say about it.
const UNCLEAR: f64 = -2.0;
const UNKNOWN: f64 = -4.0;
/// A letter is not clear when one of its symbols is this much weaker than the others.
const WEAK: f64 = 0.12;
/// A station is lost after so long without good symbols. A pause this long begins a new line.
const IDLE_S: f64 = 6.0;
const LINE_S: f64 = 3.0;

/// The codes of ASCII: https://en.wikipedia.org/wiki/Varicode. The table at arrl.org has a p that is the same as I.
const CODES: [&str; 128] = [
    "1010101011", "1011011011", "1011101101", "1101110111", "1011101011", "1101011111", "1011101111", "1011111101",
    "1011111111", "11101111", "11101", "1101101111", "1011011101", "11111", "1101110101", "1110101011",
    "1011110111", "1011110101", "1110101101", "1110101111", "1101011011", "1101101011", "1101101101", "1101010111",
    "1101111011", "1101111101", "1110110111", "1101010101", "1101011101", "1110111011", "1011111011", "1101111111",
    "1", "111111111", "101011111", "111110101", "111011011", "1011010101", "1010111011", "101111111",
    "11111011", "11110111", "101101111", "111011111", "1110101", "110101", "1010111", "110101111",
    "10110111", "10111101", "11101101", "11111111", "101110111", "101011011", "101101011", "110101101",
    "110101011", "110110111", "11110101", "110111101", "111101101", "1010101", "111010111", "1010101111",
    "1010111101", "1111101", "11101011", "10101101", "10110101", "1110111", "11011011", "11111101",
    "101010101", "1111111", "111111101", "101111101", "11010111", "10111011", "11011101", "10101011",
    "11010101", "111011101", "10101111", "1101111", "1101101", "101010111", "110110101", "101011101",
    "101110101", "101111011", "1010101101", "111110111", "111101111", "111111011", "1010111111", "101101101",
    "1011011111", "1011", "1011111", "101111", "101101", "11", "111101", "1011011",
    "101011", "1101", "111101011", "10111111", "11011", "111011", "1111", "111",
    "111111", "110111111", "10101", "10111", "101", "110111", "1111011", "1101011",
    "11011111", "1011101", "111010101", "1010110111", "110111011", "1010110101", "1011010111", "1110110101",
];
/// Codes have ten bits at most, or twelve outside ASCII. This is more, with the two zeros.
const TOO_LONG: u32 = 1 << 14;

/// How strong a symbol is `at` symbols from its middle, as it is sent.
fn pulse(at: f64) -> f64 {
    if at.abs() < 1.0 { 0.5 + 0.5 * (PI * at).cos() } else { 0.0 }
}

/// What a symbol is weighed with, up to three symbols away: itself, less what it shares with its neighbours (a sixth of each).
static WEIGHTS: LazyLock<Vec<f64>> = LazyLock::new(|| {
    const SHARED: f64 = -0.171_573;
    let weigh = |at: f64| (-2..=2).map(|k: i32| SHARED.powi(k.abs()) * pulse(at - k as f64)).sum();
    (0..=3 * FINELY + 1).map(|i| weigh(i as f64 / FINELY as f64)).collect()
});
const FINELY: usize = 256;

fn letter(code: u32) -> Option<char> {
    let text = format!("{code:b}");
    CODES.iter().position(|c| *c == text).map(|i| i as u8 as char)
}

/// How many bits likelier a letter is in text than where the phase turns by chance. By chance too nearly every code is a
/// letter, one in four a space and one in eight an e, and every other time there are more than two zeros before the next.
fn likelier(c: Option<char>, code: u32, before: Option<char>, paused: bool) -> f64 {
    let often = match c {
        None => return UNKNOWN,
        Some(' ') if before == Some(' ') => 0.01,
        Some(' ') => 0.17,
        Some('e') => 0.1,
        Some('a' | 'i' | 'n' | 'o' | 'r' | 's' | 't') => 0.055,
        Some('c' | 'd' | 'h' | 'l' | 'm' | 'u') => 0.03,
        Some('a'..='z' | '\r' | '\n') => 0.01,
        Some('A'..='Z' | '0'..='9') => 0.006,
        Some(c) if c.is_control() || !c.is_ascii() => 0.000_1,
        Some(_) => 0.002,
    };
    let chance = 0.5f64.powi(33 - code.leading_zeros() as i32);
    (often / chance).log2() + if paused { -0.7 } else { 0.6 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Letter {
    /// None for a code that isn't there.
    c: Option<char>,
    clear: bool,
    /// Where it ended in the sound.
    at: u64,
}

struct Symbol {
    v: Complex64,
    /// A quarter of a symbol, half of one and three quarters later.
    later: [Complex64; 3],
    /// Its middle, in samples of the station.
    at: f64,
}

/// Follows one station.
struct Reader {
    hz: f64,
    baud: f64,
    /// The sound where it began, and what brings it down.
    began: u64,
    turn: Complex64,
    phase: Complex64,
    down: ComplexDecimator,
    /// The station around zero, and how many samples were before it.
    x: Vec<Complex32>,
    gone: usize,
    /// Samples a symbol, and the middle of the next one.
    per: f64,
    next: f64,
    /// The symbols whose neighbours aren't all there yet.
    symbols: VecDeque<Symbol>,
    /// The phase of the last symbol that was read, how much it goes on in one, and that symbol.
    angle: f64,
    drift: f64,
    before: f64,
    /// The turns in the strength of the station: they say where the middle of a symbol is.
    clock: Complex64,
    code: u32,
    weakest: f64,
    /// Good symbols in a row; how much of the last ones turned round; when there was a good one, in samples of the sound.
    good: usize,
    turned: f64,
    quality: f64,
    last: u64,
    /// How many bits likelier the latest letters are in text than by chance, the one before, and whether there was a pause.
    text: f64,
    letter: Option<char>,
    paused: bool,
}

impl Reader {
    fn new(hz: f64, baud: f64, sound_rate: f64, began: u64) -> Reader {
        let rate = sound_rate / DOWN as f64;
        Reader {
            hz, baud, began, turn: Complex64::from_polar(1.0, -TAU * hz / sound_rate), phase: Complex64::new(1.0, 0.0),
            down: ComplexDecimator::new(lowpass(8 * DOWN + 1, 0.42 * rate, sound_rate), DOWN), x: Vec::new(), gone: 0,
            per: rate / baud, next: 3.0 * rate / baud, symbols: VecDeque::new(), angle: 0.0, drift: 0.0, before: 0.0,
            clock: Complex64::default(), code: TOO_LONG, weakest: 1.0, good: 0, turned: 0.0, quality: 0.0, last: began,
            text: 0.0, letter: None, paused: true,
        }
    }

    fn tune(&mut self, sound: &[f32]) {
        let moved: Vec<Complex32> = sound
            .iter()
            .map(|&v| {
                self.phase *= self.turn;
                let p = self.phase * v as f64;
                Complex32::new(p.re as f32, p.im as f32)
            })
            .collect();
        self.phase /= self.phase.norm();
        self.down.process(&moved, &mut self.x);
    }

    /// The place in the sound of a place in the station.
    fn place(&self, at: f64) -> u64 {
        self.began + (at.max(0.0) * DOWN as f64) as u64
    }

    fn symbol(&self, at: f64) -> Complex64 {
        let from = ((at - 3.0 * self.per).ceil().max(self.gone as f64) as usize) - self.gone;
        let to = (((at + 3.0 * self.per).floor() as usize).saturating_sub(self.gone) + 1).min(self.x.len());
        let (first, step) = (((from + self.gone) as f64 - at) / self.per * FINELY as f64, FINELY as f64 / self.per);
        let mut sum = Complex64::default();
        for (i, v) in self.x[from.min(to)..to].iter().enumerate() {
            let w = WEIGHTS[(first + i as f64 * step).abs().round() as usize];
            sum += Complex64::new(v.re as f64, v.im as f64) * w;
        }
        sum / self.per
    }

    fn push(&mut self, sound: &[f32]) -> Vec<Letter> {
        self.tune(sound);
        self.read()
    }

    /// The letters of what is there and wasn't read yet.
    fn read(&mut self) -> Vec<Letter> {
        let mut out = Vec::new();
        while self.next + 4.0 * self.per + 1.0 < (self.gone + self.x.len()) as f64 {
            let later = [0.25, 0.5, 0.75].map(|part| self.symbol(self.next + part * self.per));
            self.symbols.push_back(Symbol { v: self.symbol(self.next), later, at: self.next });
            self.next += self.per;
            if self.symbols.len() > 2 * BESIDE {
                out.extend(self.one());
                self.symbols.pop_front();
            }
        }
        let old = (self.next - 4.0 * self.per).max(0.0) as usize;
        let old = old.saturating_sub(self.gone).min(self.x.len());
        self.x.drain(..old);
        self.gone += old;
        out
    }

    /// Reads the symbol that has `BESIDE` others on each side.
    fn one(&mut self) -> Option<Letter> {
        // without their signs all of them have one phase
        let turned = |k: usize| Complex64::from_polar(1.0, -(k as f64 - BESIDE as f64) * self.drift);
        let sum: Complex64 = self.symbols.iter().enumerate().map(|(k, s)| (s.v * turned(k)).powi(2)).sum();
        let expected = self.angle + self.drift;
        let off = (sum.arg() / 2.0 - expected + PI / 2.0).rem_euclid(PI) - PI / 2.0;
        self.angle = expected + off;
        let line = |k: usize| (self.symbols[k].v * turned(k) * Complex64::from_polar(1.0, -self.angle)).re;
        let n = self.symbols.len() as f64;
        let strength = (0..self.symbols.len()).map(|k| line(k).abs()).sum::<f64>() / n;
        let power = self.symbols.iter().map(|s| s.v.norm_sqr()).sum::<f64>() / n;
        let quality = strength * strength / power.max(1e-30);
        let (v, at) = (line(BESIDE) / strength.max(1e-30), self.symbols[BESIDE].at);

        let before = std::mem::replace(&mut self.before, v);
        self.turned += (((-v * before).clamp(0.0, 1.0)) - self.turned) / (2 * BESIDE) as f64;
        self.quality += (quality - self.quality) / LONG;
        self.good = if quality > GOOD { self.good + 1 } else { 0 };
        if quality > GOOD {
            self.last = self.place(at);
            // the phase of the first one says nothing about how it goes on
            if self.good > 1 {
                self.drift += 0.08 * off;
            }
            self.keep_time();
        }

        self.weakest = self.weakest.min(v.abs()).min(before.abs());
        // what is too long stays so
        self.code = (self.code << 1 | u32::from(v * before > 0.0)) & 0xffff | self.code & TOO_LONG;
        if self.code & 3 != 0 {
            return None;
        }
        if self.code == 0 {
            self.weakest = 1.0;
            self.paused = true;
            return None;
        }
        let code = std::mem::take(&mut self.code) >> 2;
        let clear = std::mem::replace(&mut self.weakest, 1.0) > WEAK;
        let c = letter(code).filter(|_| code < TOO_LONG >> 2);
        let before = std::mem::replace(&mut self.letter, c);
        let paused = std::mem::take(&mut self.paused);
        let more = if clear { likelier(c, code, before, paused) } else { UNCLEAR };
        self.text = if self.good < BESIDE { 0.0 } else { (self.text + more).max(0.0) };
        // a steady tone is how a transmission ends, and it begins with turns
        (self.good >= BESIDE && code < TOO_LONG >> 2).then(|| Letter { c, clear, at: self.place(at) })
    }

    /// The tone is weakest halfway between two symbols that differ, and strongest in the middle.
    fn keep_time(&mut self) {
        let symbol = &self.symbols[BESIDE];
        let parts = std::iter::once(symbol.v).chain(symbol.later).enumerate();
        let sum: Complex64 = parts
            .map(|(i, v)| {
                let part = i as f64 / 4.0;
                let line = (v * Complex64::from_polar(1.0, -self.angle - part * self.drift)).re;
                line * line * Complex64::from_polar(1.0, -TAU * part)
            })
            .sum();
        self.clock += (sum - self.clock) / 100.0;
        let late = -self.clock.arg() / TAU;
        let step = 0.02 * late;
        self.next += step * self.per;
        self.clock *= Complex64::from_polar(1.0, TAU * step);
    }

    /// It is one, by the latest symbols and letters.
    fn certain(&self) -> bool {
        self.good >= MANY && self.quality > SURE && self.turned > TURNED && self.text > WRITTEN
    }

    /// A station near `hz`, when there is one, and what it has sent.
    fn find(hz: f64, sound: &[f32], sound_rate: f64, began: u64) -> Option<(Reader, Vec<Letter>)> {
        let mut r = Reader::new(hz, BAUDS[0], sound_rate, began);
        r.tune(sound);
        let rate = sound_rate / DOWN as f64;
        let mut alone = Vec::new();
        ComplexDecimator::new(lowpass(65, ALONE_HZ, rate), 1).process(&r.x, &mut alone);
        let size = (2 * alone.len()).next_power_of_two();
        let mut square = vec![Complex32::default(); size];
        square.iter_mut().zip(&alone).for_each(|(s, v)| *s = v * v);
        let power = square.iter().map(|v| v.norm_sqr()).sum::<f32>();
        FftPlanner::new().plan_fft_forward(size).process(&mut square);
        let most = (2.0 * OFF_HZ / rate * size as f64) as i64;
        let (strong, k) = (-most..=most)
            .map(|k| (square[k.rem_euclid(size as i64) as usize].norm_sqr(), k))
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        if (strong / power.max(1e-30)) < CLEAR_TONE as f32 {
            return None;
        }
        let hz = hz + k as f64 * rate / size as f64 / 2.0;
        let mut r = Reader::new(hz, BAUDS[0], sound_rate, began);
        r.tune(sound);
        // The middle of a symbol, and the speed: turns alone, one after another, look as good at twice their speed.
        let mut best = (0.0, 0.0, 0.0);
        for baud in BAUDS {
            let r = Reader { per: rate / baud, x: r.x.clone(), ..Reader::new(hz, baud, sound_rate, began) };
            let times = (0..TIMES).map(|i| (3.0 + i as f64 / TIMES as f64) * r.per);
            let (keyed, at) = times.map(|at| (r.keyed(at), at)).max_by(|a, b| a.0.total_cmp(&b.0))?;
            if keyed > 1.5 * best.0 {
                best = (keyed, baud, at);
            }
        }
        let (keyed, baud, at) = best;
        if keyed < KEYED {
            return None;
        }
        let mut r = Reader::new(hz, baud, sound_rate, began);
        r.next = at;
        let letters = r.push(sound);
        Some((r, letters))
    }

    /// How much better the symbols of the best two seconds lie on two points than what is halfway between them, when the
    /// middle of the first one is `at`; 0 when they don't at all, or hardly turn round.
    fn keyed(&self, at: f64) -> f64 {
        let end = self.x.len() as f64 - 3.5 * self.per;
        let times: Vec<f64> = std::iter::successors(Some(at), |a| Some(a + self.per)).take_while(|&a| a < end).collect();
        // strength, power and turns in a short time, when the phase is one
        let part = |times: &[f64], away: f64| {
            let s: Vec<Complex64> = times.iter().map(|a| self.symbol(a + away)).collect();
            let turn = Complex64::from_polar(1.0, -s.iter().map(|v| v * v).sum::<Complex64>().arg() / 2.0);
            let strength = s.iter().map(|v| (v * turn).re.abs()).sum::<f64>();
            let turns = s.windows(2).map(|v| (-(v[0] * v[1].conj()).re).max(0.0)).sum::<f64>();
            [strength * strength / s.len() as f64, s.iter().map(|v| v.norm_sqr()).sum(), turns]
        };
        let parts: Vec<_> = times.chunks_exact(BESIDE).map(|t| (part(t, 0.0), part(t, self.per / 2.0))).collect();
        let of = |p: &[([f64; 3], [f64; 3])]| {
            let sum = |of: &dyn Fn(&([f64; 3], [f64; 3])) -> f64| p.iter().map(of).sum::<f64>().max(1e-30);
            let (power, quality) = (sum(&|p| p.0[1]), sum(&|p| p.0[0]) / sum(&|p| p.0[1]));
            let between = sum(&|p| p.1[0]) / sum(&|p| p.1[1]);
            // a tone that turns round without getting weaker is something else
            let fades = sum(&|p| p.1[1]) < FADES * power;
            if quality > FINE && fades && sum(&|p| p.0[2]) > TURNED * power { quality - between } else { 0.0 }
        };
        let long = (LONG_S * self.baud / BESIDE as f64).round() as usize;
        parts.windows(long).map(of).fold(0.0, f64::max)
    }
}

/// A station that is followed, and its letters until there are enough of them to believe in it.
struct Station {
    reader: Reader,
    found: u64,
    held: Option<Vec<Letter>>,
}

pub struct Decoder {
    low: RealDecimator,
    rate: f64,
    /// The latest sound, how many samples were before it, and when a station was looked for.
    sound: Vec<f32>,
    gone: u64,
    looked: u64,
    /// Places where there was none, and when they may be tried again.
    tried: Vec<(f64, u64)>,
    stations: Vec<Station>,
    pages: Pages,
}

impl Decoder {
    pub fn new(fs: f64) -> Decoder {
        let step = ((fs / RATE).round() as usize).max(1);
        let rate = fs / step as f64;
        Decoder {
            low: RealDecimator::new(lowpass(12 * step + 1, HIGHEST_HZ + 300.0, fs), step), rate, sound: Vec::new(), gone: 0,
            looked: 0, tried: Vec::new(), stations: Vec::new(), pages: Pages::new("psk", rate, APART_HZ),
        }
    }

    fn now(&self) -> u64 {
        self.gone + self.sound.len() as u64
    }

    /// Places in the latest sound where something as wide as a station is stronger than what is around, the strongest first.
    fn places(&self) -> Vec<f64> {
        let fft = FftPlanner::new().plan_fft_forward(FFT);
        let window: Vec<f32> = (0..FFT).map(|i| (0.5 - 0.5 * (TAU * i as f64 / FFT as f64).cos()) as f32).collect();
        let mut power = vec![0.0f32; FFT / 2];
        for part in self.sound.windows(FFT).step_by(FFT / 2) {
            let mut x: Vec<Complex32> = part.iter().zip(&window).map(|(v, w)| Complex32::new(v * w, 0.0)).collect();
            fft.process(&mut x);
            power.iter_mut().zip(&x).for_each(|(p, v)| *p += v.norm_sqr());
        }
        let bin = self.rate / FFT as f64;
        let near = |of: &[f32], i: usize, hz: f64| {
            let far = (hz / bin).round() as usize;
            of[i.saturating_sub(far)..(i + far + 1).min(of.len())].to_vec()
        };
        let wide: Vec<f32> = (0..power.len()).map(|i| near(&power, i, WIDE_HZ / 2.0).iter().sum()).collect();
        let mut out: Vec<(f32, f64)> = ((LOWEST_HZ / bin) as usize..(HIGHEST_HZ / bin) as usize)
            .filter(|&i| wide[i] >= wide[i - 1] && wide[i] > wide[i + 1])
            .filter_map(|i| {
                let mut around = near(&wide, i, 300.0);
                around.sort_by(f32::total_cmp);
                (wide[i] > STRONG as f32 * around[around.len() / 3]).then_some((wide[i], i as f64 * bin))
            })
            .collect();
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.into_iter().map(|t| t.1).collect()
    }

    pub fn push(&mut self, sound: &[f32]) {
        let begun = self.sound.len();
        self.low.process(sound, &mut self.sound);
        let now = self.now();
        let mut stations = std::mem::take(&mut self.stations);
        stations.retain_mut(|s| {
            let letters = s.reader.push(&self.sound[begun..]);
            self.told(s, letters);
            now.saturating_sub(s.reader.last) as f64 <= IDLE_S * self.rate
        });
        self.stations = stations;
        if (now - self.looked) as f64 > LOOK_S * self.rate {
            self.looked = now;
            self.look();
        }
        self.pages.tidy(now);
        let extra = self.sound.len().saturating_sub((KEPT_S * self.rate) as usize);
        self.sound.drain(..extra);
        self.gone += extra as u64;
    }

    fn look(&mut self) {
        let now = self.now();
        if (self.sound.len() as f64) < 2.0 * LONG_S * self.rate {
            return;
        }
        self.tried.retain(|t| t.1 > now);
        // what is still doubtful is looked at again: at its beginning a station may be taken for a faster one
        let again = 1.5 * LOOK_S * self.rate;
        self.stations.retain(|s| s.held.is_none() || ((now - s.found) as f64) < again);
        let free = |hz: f64, stations: &[Station]| stations.iter().all(|s| (s.reader.hz - hz).abs() > APART_HZ);
        let waits = |hz: f64| self.tried.iter().any(|t| (t.0 - hz).abs() < APART_HZ / 2.0);
        let new: Vec<f64> = self.places().into_iter().filter(|&hz| free(hz, &self.stations) && !waits(hz)).take(TRIED).collect();
        for hz in new {
            if self.stations.len() == STATIONS {
                return;
            }
            match Reader::find(hz, &self.sound, self.rate, self.gone).filter(|f| free(f.0.hz, &self.stations)) {
                Some((reader, letters)) => {
                    let mut s = Station { reader, found: now, held: Some(Vec::new()) };
                    self.told(&mut s, letters);
                    self.stations.push(s);
                }
                // the sound is kept for longer than that, so nothing is lost by it
                None => self.tried.push((hz, now + (0.5 * KEPT_S * self.rate) as u64)),
            }
        }
    }

    /// New letters of a station: held back until it is certain that it is one.
    fn told(&mut self, s: &mut Station, mut letters: Vec<Letter>) {
        if let Some(mut held) = s.held.take() {
            held.append(&mut letters);
            if !self.pages.knows(s.reader.hz) && !s.reader.certain() {
                s.held = Some(held);
                return;
            }
            letters = held;
        }
        if letters.is_empty() {
            return;
        }
        let page = self.pages.of(s.reader.hz, s.reader.baud, self.gone + self.sound.len() as u64);
        for l in letters {
            if l.at <= page.written {
                continue;
            }
            let c = l.c.filter(|_| l.clear);
            let text = &mut page.text.text;
            let begins = text.is_empty() || (l.at - page.written) as f64 > LINE_S * self.rate;
            if begins && c.is_none_or(char::is_whitespace) {
                continue;
            }
            if begins && !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            page.written = l.at;
            match c {
                None => {
                    text.push('*');
                    page.text.lost += 1;
                }
                // what was typed wrong is taken back
                Some('\u{8}') => {
                    text.pop();
                }
                // lines end with one of these, or with both
                Some('\r' | '\n') if !text.ends_with('\n') => text.push('\n'),
                Some(c) if !c.is_control() => text.push(c),
                Some(_) => (),
            }
        }
    }

    /// The texts that have ended.
    pub fn take(&mut self) -> Vec<Text> {
        self.pages.take()
    }

    /// Those that are coming in, as they stand.
    pub fn texts(&self) -> Vec<Text> {
        self.pages.texts(self.now())
    }

    /// The listening is over: so are the texts.
    pub fn end(&mut self) {
        self.stations.clear();
        self.pages.end(self.now());
    }
}

/// Types a text again and again, for the demo and the tests.
pub struct Sender {
    signs: Vec<bool>,
    baud: f64,
    fs: f64,
    n: u64,
}

impl Sender {
    pub fn new(text: &str, baud: f64, fs: f64) -> Sender {
        // zeros before the text let a receiver find it, a steady tone ends it
        let bits = "0".repeat(48) + &text.bytes().map(|c| format!("{}00", CODES[c as usize & 127])).collect::<String>() + &"1".repeat(32);
        let mut sign = true;
        let mut signs: Vec<bool> = Vec::new();
        for b in bits.bytes() {
            sign ^= b == b'0';
            signs.push(sign);
        }
        Sender::of(signs, baud, fs)
    }

    /// Whether the tone is as it was at first, in each symbol.
    pub(crate) fn of(signs: Vec<bool>, baud: f64, fs: f64) -> Sender {
        Sender { signs, baud, fs, n: 0 }
    }

    pub fn seconds(&self) -> f64 {
        self.signs.len() as f64 / self.baud
    }

    /// The strength of the next samples, -1 to 1.
    pub fn next(&mut self, n: usize) -> Vec<f32> {
        let sign = |k: u64| if self.signs[(k % self.signs.len() as u64) as usize] { 1.0 } else { -1.0 };
        let out = (self.n..self.n + n as u64).map(|i| {
            let at = i as f64 * self.baud / self.fs;
            let (k, part) = (at as u64, at.fract());
            (sign(k) * pulse(part) + sign(k + 1) * pulse(part - 1.0)) as f32
        });
        let out = out.collect();
        self.n += n as u64;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::Rng;

    const FS: f64 = 24_000.0;
    const TEXT: &str = "\r\nCQ CQ de Q0TEST Q0TEST pse k\r\nHello Max, name is Eva, rig 5 W into a dipole.\r\nWX: sunny, 21 C (dry)? 73!\r\n";

    /// Noise that is so strong in 3 kHz as a station of 0 dB.
    fn noise(seconds: f64, seed: u64) -> Vec<f32> {
        let mut g = Rng(seed);
        (0..(seconds * FS) as usize).map(|_| 0.05 * g.gauss()).collect()
    }

    /// Adds a station from `from` seconds on, `db` over the noise in 3 kHz. `hz` and `strength` go by the second.
    fn add(x: &mut [f32], from: f64, tx: &mut Sender, db: f64, hz: impl Fn(f64) -> f64, strength: impl Fn(f64) -> f64) {
        // text has about three quarters of the power of a steady tone
        let strong = 0.05 * (3_000.0 / (FS / 2.0) * 10f64.powf(db / 10.0) / 0.75 * 2.0).sqrt();
        let (from, n) = ((from * FS) as usize, (tx.seconds() * FS) as usize);
        let mut phase = 1.0;
        for (i, s) in tx.next(n.min(x.len() - from)).into_iter().enumerate() {
            let t = i as f64 / FS;
            phase += TAU * hz(t) / FS;
            x[from + i] += (strong * strength(t) * s as f64 * phase.sin()) as f32;
        }
    }

    fn read(sound: &[f32]) -> Vec<Text> {
        let mut d = Decoder::new(FS);
        let mut out = Vec::new();
        for part in sound.chunks(4_800) {
            d.push(part);
            out.extend(d.take());
        }
        d.end();
        out.extend(d.take());
        out
    }

    fn right(text: &str, got: &str) -> f64 {
        crate::rtty::right(&text.replace("\r\n", "\n"), got)
    }

    fn one(baud: f64, db: f64, seed: u64) -> Vec<Text> {
        let mut tx = Sender::new(TEXT, baud, FS);
        let mut x = noise(tx.seconds() + 6.0, seed);
        add(&mut x, 3.0, &mut tx, db, |_| 1_234.5, |_| 1.0);
        read(&x)
    }

    #[test]
    fn every_letter_has_its_own_code() {
        for (i, c) in CODES.iter().enumerate() {
            assert!(c.starts_with('1') && c.ends_with('1') && !c.contains("00"), "{i}: {c}");
            assert_eq!(CODES.iter().filter(|o| *o == c).count(), 1, "{i}: {c}");
        }
    }

    #[test]
    fn reads_a_text_in_noise() {
        for (baud, db) in [(31.25, 20.0), (31.25, -10.0), (62.5, 20.0), (62.5, -7.0)] {
            let got = one(baud, db, 3);
            assert_eq!(got.len(), 1, "{baud} Bd, {db} dB: {got:?}");
            assert!((got[0].middle_hz - 1_234.5).abs() < 1.0 && got[0].baud == baud, "{got:?}");
            let all = TEXT.replace("\r\n", "\n");
            assert_eq!(got[0].text.trim(), all.trim(), "{baud} Bd, {db} dB");
        }
    }

    #[test]
    fn reads_many_at_once() {
        let places = [(420.0, 0.0), (500.0, 25.0), (570.0, 5.0), (900.0, -6.0), (1_400.0, 15.0), (1_460.0, -3.0), (2_600.0, 10.0)];
        let mut x = noise(48.0, 5);
        for (k, &(hz, db)) in places.iter().enumerate() {
            let text = format!("CQ CQ CQ de Q0T{k} Q0T{k} Q0T{k}, my name is number {k} and I send {db} dB. Bye {k}");
            add(&mut x, k as f64, &mut Sender::new(&text, 31.25, FS), db, |_| hz, |_| 1.0);
        }
        let mut got = read(&x);
        got.sort_by(|a, b| a.middle_hz.total_cmp(&b.middle_hz));
        assert_eq!(got.len(), places.len(), "{got:?}");
        for (k, t) in got.iter().enumerate() {
            assert!((t.middle_hz - places[k].0).abs() < 1.0, "{t:?}");
            assert!(right(&format!("CQ CQ CQ de Q0T{k} Q0T{k} Q0T{k}, my name is number {k} and"), &t.text) > 0.95, "{t:?}");
        }
    }

    #[test]
    fn begins_with_the_first_letter() {
        let texts = [
            ("CQ CQ CQ de Q0AA Q0AA Q0AA pse k", 700.0),
            ("Q1BBB de Q2CC, hello Max, thanks for the call. My name is Eva", 1_240.0),
            ("4Q3D de Q5EE, solid copy. WX here is sunny, 21 C. Best 73", 1_885.0),
        ];
        let mut x: Vec<f32> = noise(30.0, 8).iter().map(|v| 0.05 * v).collect();
        for (text, hz) in texts {
            add(&mut x, 0.0, &mut Sender::new(text, 31.25, FS), 10.0, |_| hz, |_| 1.0);
        }
        let mut got = read(&x);
        got.sort_by(|a, b| a.middle_hz.total_cmp(&b.middle_hz));
        assert_eq!(got.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), texts.map(|t| t.0));
    }

    #[test]
    fn two_who_talk_are_one_text() {
        let mut x = noise(66.0, 6);
        add(&mut x, 1.0, &mut Sender::new("Hello Max, how do you read me? Q1AA de Q2BB pse k", 31.25, FS), 0.0, |_| 1_000.0, |_| 1.0);
        add(&mut x, 30.0, &mut Sender::new("Hi Eva, all is fine here, solid copy. Q2BB de Q1AA k", 31.25, FS), 6.0, |_| 1_004.0, |_| 1.0);
        let got = read(&x);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].text, "Hello Max, how do you read me? Q1AA de Q2BB pse k\nHi Eva, all is fine here, solid copy. Q2BB de Q1AA k");
    }

    #[test]
    fn follows_a_station_that_drifts_and_fades() {
        // 6 Hz in the whole text, a clock that is 300 ppm off, and fades of 14 dB
        let mut tx = Sender::new(TEXT, 31.25 * 1.000_3, FS);
        let mut x = noise(tx.seconds() + 5.0, 7);
        let all = tx.seconds();
        add(&mut x, 2.0, &mut tx, 3.0, |t| 1_800.0 + 6.0 * t / all, |t| 0.6 + 0.4 * (TAU * t / 7.0).cos());
        let got = read(&x);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(right(TEXT, &got[0].text) > 0.98, "{got:?}");
    }

    /// How sure the codes of a stream of bits make it, letter by letter.
    fn sure(bits: impl Iterator<Item = bool>) -> Vec<f64> {
        let (mut code, mut before, mut paused, mut text) = (0u32, None, false, 0.0f64);
        let mut out = Vec::new();
        for bit in bits {
            code = (code << 1 | u32::from(bit)) & 0xffff;
            if code & 3 != 0 {
                continue;
            }
            if code == 0 {
                paused = true;
                continue;
            }
            let c = letter(std::mem::take(&mut code) >> 2);
            // as Reader does it
            text = (text + likelier(c, code_of(c), before, std::mem::take(&mut paused))).max(0.0);
            before = c;
            out.push(text);
        }
        out
    }

    fn code_of(c: Option<char>) -> u32 {
        c.map_or(1, |c| u32::from_str_radix(CODES[c as usize], 2).unwrap())
    }

    #[test]
    fn letters_say_whether_it_is_text() {
        let texts = [
            "CQ CQ de Q0TEST", "the weather here is sunny and dry", "hallo Max, danke fuer den Anruf", "witam, tu Ewa, dziekuje za raport",
            "NAME IS MAX MAX", "hola, gracias por la llamada", "599 599 001 001 k",
        ];
        for text in texts {
            let bits: String = text.bytes().map(|c| format!("{}00", CODES[c as usize])).collect();
            let sure = sure(bits.bytes().map(|b| b == b'1'));
            let begins = sure.iter().position(|s| *s > WRITTEN);
            assert!(begins.is_some_and(|n| n < 24), "{text}: {sure:.0?}");
        }
        // five hours of chance at 31.25 Bd: it is taken for text once in half an hour at most
        let mut g = crate::ofdm::synth::Rng(3);
        let sure = sure((0..562_500).map(|_| g.next() < 0.5));
        let n = sure.windows(2).filter(|s| s[0] <= WRITTEN && s[1] > WRITTEN).count();
        assert!(n <= 10, "{n}");
    }

    #[test]
    fn nothing_from_other_sounds() {
        for (name, x) in crate::written::sounds::others(FS) {
            let got = read(&x);
            assert!(got.is_empty(), "{name}: {got:?}");
        }
    }

    #[test]
    #[ignore = "how weak it may be, by hand"]
    fn how_weak() {
        for baud in BAUDS {
            for db in [0.0, -6.0, -8.0, -10.0, -11.0, -12.0, -13.0, -14.0, -15.0, -16.0] {
                let got: Vec<Vec<Text>> = (0..5).map(|seed| one(baud, db, seed)).collect();
                let of = |got: &Vec<Text>| got.iter().map(|t| right(TEXT, &t.text)).fold(0.0, f64::max);
                let mean = got.iter().map(of).sum::<f64>() / got.len() as f64;
                println!("{baud} Bd, {db} dB: {:.0} %  {:?}", 100.0 * mean, got[0].first().map(|t| &t.text));
            }
        }
    }
}
