//! MFSK in the sound of what is being listened to: radio amateurs who type to each other in single sideband, and Shortwave
//! Radiogram, a programme that broadcasts texts and pictures inside ordinary stations in AM. One tone at a time out of 16
//! carries four bits. MFSK16 has 15.625 of them a second, as many hertz apart, and MFSK32, 64 and 128 are the same two, four
//! and eight times as fast and as wide. The specification is by Murray Greenman (ZL1BPU) and Nino Porcino (IZ8BLY),
//! qsl.net/zl1bpu/MFSK. What fldigi added to it (the faster ones, pictures) isn't written down anywhere that was found: the
//! numbers are from its source, the code isn't.
//!
//! The tones are numbered by a Gray code, from the lowest up. A letter has a code of 3 to 12 bits, a convolutional code (K=7)
//! makes two of each bit, and the four bits of a tone are sent `depth` tones apart, so that a crackle doesn't take all of
//! them. How well what came agrees with that code tells a station from anything else, so nothing else is needed to know
//! which of the four it is, or where.
//!
//! A picture is announced in the text (`Pic:300x200C;`), and then it is one tone whose pitch is the brightness, a line after
//! another, in colour three times a line. How long it takes follows from its size, and nothing in it keeps the time, so that
//! comes from the text before it.

use std::collections::VecDeque;
use std::f64::consts::{PI, TAU};
use std::sync::LazyLock;

use rustfft::FftPlanner;
use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::filter::{RealDecimator, convolve_same, lowpass};
use crate::written::{Pages, Text, how_often};

/// What a transmission begins and ends with.
const BEGINS: u8 = 2;
const ENDS: u8 = 4;

const TONES: usize = 16;
const BITS: usize = 4;
/// The convolutional code: its two sums, the latest bit the lowest.
const POLYS: [u32; 2] = [0x6d, 0x4f];
const STATES: usize = 64;
/// How many bits later one is decided.
const DEEP: usize = 56;

/// The sound is brought down to about this, and has its stations between these.
const RATE: f64 = 8_000.0;
const LOWEST_HZ: f64 = 200.0;
const HIGHEST_HZ: f64 = 3_100.0;
/// What is kept for a station that is found later, how much of it is looked at for one, and how often.
const KEPT_S: f64 = 12.0;
const LOOKED_AT_S: f64 = 8.0;
const LOOK_S: f64 = 2.0;
/// The share of the strongest of the tones in all that is around them, on average, where it is worth trying to read. A signal
/// has nearly 1, noise 0.17.
const ONE_TONE: f64 = 0.23;
/// Places that are tried for each of the modes.
const TRIED: usize = 2;
/// How well the bits agree with the code: 1 in a clear signal, about 0.7 in noise, which hardly ever has more than the first
/// for long. Letters are read above it, and are clear when the bits up to so many before and after their end are above the
/// second, and each of these two halves above the third. When a station begins or ends, one half has next to nothing of the
/// other's strength: it is taken for so much of it, or a strong station would vouch for the noise after it.
const READ: f64 = 0.88;
const CLEAR: f64 = 0.86;
const HALF: f64 = 0.78;
const FAINT: f64 = 0.35;
const AROUND: i64 = 24;
/// So many bits say it, on average. Before a station is believed it has to stay above this for so many bits, with so many
/// different letters in them, which have to be so many bits likelier in a text than by chance. And a tone that is keyed
/// agrees with any code wherever it is silent, so the strength has to be spread over so many tones.
const LONG: f64 = 64.0;
const SURE: f64 = 0.90;
const STEADY: i64 = 160;
const DIFFERENT: usize = 5;
const USED: f64 = 6.0;
const WRITTEN: f64 = 18.0;
/// A station is lost after so long without agreement.
const LOST_S: f64 = 6.0;
/// Two that are closer than this are one station.
const APART_HZ: f64 = 60.0;
/// A pause this long begins a new line.
const LINE_S: f64 = 8.0;

/// A picture's first pixel comes so long after the tones before it.
const PROLOGUE_S: f64 = 352.0 / 8_000.0;
/// No picture takes longer than this: its size was misread.
const LONGEST_S: f64 = 1_200.0;
/// How even the strength of a picture's tone is, line by line: 1 when it is clear, 0.79 in noise. Its station is gone when it
/// was under the first for so long, on average, and the lines before that are kept up to the last ones above the second.
const GONE: f64 = 0.82;
const GONE_S: f64 = 6.0;
const DRAWN: f64 = 0.84;
/// Ended pictures kept for whoever asks.
const KEEP: usize = 4;

#[derive(Debug, PartialEq)]
pub struct Mode {
    pub name: &'static str,
    /// Tones a second, and hertz between them.
    pub baud: f64,
    depth: usize,
    /// Zeros that push the last letter through the code before a picture and at the end; a third of them comes first.
    zeros: usize,
}

pub const MODES: [Mode; 4] = [
    Mode { name: "MFSK16", baud: 15.625, depth: 10, zeros: 107 },
    Mode { name: "MFSK32", baud: 31.25, depth: 10, zeros: 107 },
    Mode { name: "MFSK64", baud: 62.5, depth: 10, zeros: 180 },
    Mode { name: "MFSK128", baud: 125.0, depth: 20, zeros: 214 },
];

pub fn mode_of(name: &str) -> Option<&'static Mode> {
    MODES.iter().find(|m| m.name == name)
}

/// The characters from the shortest code to the longest. A code begins with 1, ends with 00 and has no 001 inside, so 001 is
/// where a letter ends, and the codes are all such numbers from 4 on, one after another.
const OFTEN: &[u8] = b" etoainrslhdcumfpgybwvkxqzj,\x08\rTSEAIOCRD0MP1LFNB2G3HU5W6X4YK87V9QJZ'!?.-=+/:)(;\"&@%$`_*|><\\^#{}[]~";

/// The code of each byte.
static CODES: LazyLock<[u32; 256]> = LazyLock::new(|| {
    let controls = (0..32).filter(|c| ![8, 13].contains(c));
    let bytes = OFTEN.iter().copied().chain(160..=255).chain(controls).chain(127..160);
    let codes = (4u32..).filter(|c| c & 3 == 0 && (0..32).all(|i| c >> i & 7 != 1 || c >> i == 1));
    let mut out = [0; 256];
    bytes.zip(codes).for_each(|(b, c)| out[b as usize] = c);
    out
});

fn byte_of(code: u32) -> Option<u8> {
    CODES.iter().position(|c| *c == code).map(|i| i as u8)
}

const FRAMED: f64 = 6.0;

/// How many bits likelier a byte is in a text than by chance, where nearly every code is one and the short ones are common.
fn likelier(byte: u8, before: Option<u8>) -> f64 {
    match (byte, before) {
        // once in every text, and by chance seldom
        (BEGINS | ENDS, _) => FRAMED,
        // the second half of a letter in UTF-8 makes up for the first
        (0x80..0xc0, Some(0xc2..0xf0)) => 4.0,
        (0x80.., _) => -3.0,
        _ => how_often(byte as char, before.map(char::from)).log2() + (32 - CODES[byte as usize].leading_zeros()) as f64,
    }
}

/// The two bits that are sent for the latest of the last seven.
fn coded(register: u32) -> [bool; 2] {
    POLYS.map(|p| (register & p).count_ones() & 1 == 1)
}

/// The Viterbi decoder of a stream without an end: a bit for each pair, `DEEP` later, with what came for it.
struct Trellis {
    metric: [f32; STATES],
    /// Which of the two states before is the likelier one, a bit for each state.
    from: VecDeque<u64>,
    pairs: VecDeque<[f32; 2]>,
}

impl Trellis {
    fn new() -> Trellis {
        Trellis { metric: [0.0; STATES], from: VecDeque::new(), pairs: VecDeque::new() }
    }

    fn push(&mut self, pair: [f32; 2]) -> Option<(bool, [f32; 2])> {
        let mut next = [0f32; STATES];
        let mut from = 0u64;
        for (to, n) in next.iter_mut().enumerate() {
            let way = |old: usize| {
                let sent = coded((old << 6 | to) as u32);
                let gain = |i: usize| if sent[i] { pair[i] } else { -pair[i] };
                self.metric[old << 5 | to >> 1] + gain(0) + gain(1)
            };
            let (a, b) = (way(0), way(1));
            *n = a.max(b);
            from |= u64::from(b > a) << to;
        }
        let most = next.iter().copied().fold(f32::MIN, f32::max);
        self.metric = next.map(|v| v - most);
        self.from.push_back(from);
        self.pairs.push_back(pair);
        if self.from.len() < DEEP {
            return None;
        }
        let mut s = (0..STATES).max_by(|&a, &b| self.metric[a].total_cmp(&self.metric[b])).unwrap();
        for f in self.from.iter().skip(1).rev() {
            s = s >> 1 | ((f >> s & 1) as usize) << 5;
        }
        self.from.pop_front();
        self.pairs.pop_front().map(|p| (s & 1 == 1, p))
    }
}

/// A part of the sound, and how many samples were before it.
#[derive(Clone, Copy)]
struct Stretch<'a> {
    sound: &'a [f32],
    gone: u64,
    rate: f64,
}

impl Stretch<'_> {
    fn end(&self) -> f64 {
        (self.gone + self.sound.len() as u64) as f64
    }

    /// The samples from `at` on, nothing where there are none.
    fn from(&self, at: f64, n: usize) -> impl Iterator<Item = f32> + '_ {
        let first = at.round() as i64 - self.gone as i64;
        (first..first + n as i64).map(|i| if i < 0 { 0.0 } else { self.sound.get(i as usize).copied().unwrap_or(0.0) })
    }

    /// How much of a tone there is in the `n` samples from `at` on, with its phase.
    fn tone(&self, hz: f64, at: f64, n: usize) -> Complex64 {
        let turn = Complex64::from_polar(1.0, -TAU * hz / self.rate);
        let mut phase = Complex64::from_polar(1.0, -TAU * (hz / self.rate * at.round()).fract());
        self.from(at, n)
            .map(|v| {
                let x = phase * v as f64;
                phase *= turn;
                x
            })
            .sum()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Letter {
    byte: u8,
    clear: bool,
    /// Where it was sent, in samples of the sound.
    at: u64,
}

/// What a picture's announcement says.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Header {
    width: usize,
    height: usize,
    colour: bool,
    /// Samples a pixel at 8 kHz.
    long: usize,
}

impl Header {
    /// The one that `text` ends with.
    fn at_the_end_of(text: &[u8]) -> Option<Header> {
        let text = text.strip_suffix(b";")?;
        let text = std::str::from_utf8(&text[text.iter().rposition(|c| *c == b'P')?..]).ok()?;
        let (width, rest) = text.strip_prefix("Pic:")?.split_once('x')?;
        let (rest, long) = match rest.split_once('p') {
            None => (rest, 8),
            Some((r, "4")) => (r, 4),
            Some((r, "2")) => (r, 2),
            _ => return None,
        };
        let (height, colour) = rest.strip_suffix('C').map_or((rest, false), |r| (r, true));
        let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<usize>().ok()).flatten().filter(|n| (1..4096).contains(n));
        let h = Header { width: number(width)?, height: number(height)?, colour, long };
        (h.seconds() < LONGEST_S).then_some(h)
    }

    fn lines(&self) -> usize {
        self.height * if self.colour { 3 } else { 1 }
    }

    fn seconds(&self) -> f64 {
        (self.lines() * self.width * self.long) as f64 / 8_000.0
    }
}

/// Follows one station.
struct Reader {
    mode: &'static Mode,
    /// Halfway between the lowest and the highest tone.
    middle_hz: f64,
    rate: f64,
    /// Samples a tone lasts, where the next one begins, and how many there were.
    long: f64,
    next: f64,
    n: i64,
    /// The turns of each of the tones around their middle.
    turns: Vec<Complex32>,
    /// The last three tones, the share of each in its time, and where they began.
    last: VecDeque<(usize, f64, f64)>,
    /// How much the tones have said about time and pitch.
    known: f64,
    clock: Clock,
    /// Bits of the last tones: how much likelier each is a 1.
    soft: VecDeque<[f32; BITS]>,
    trellis: Trellis,
    /// Bits that came out, the last seven of them, and those of the letter that is coming.
    bits: i64,
    register: u32,
    code: u32,
    /// How much of what came agrees with the code, and all of it.
    agree: [f64; 2],
    /// The same for each of the latest bits, and the letters that wait for more of them, with the bit that ended each.
    near: VecDeque<[f64; 2]>,
    held: VecDeque<(i64, u8)>,
    /// When it last did, in samples of the sound.
    good: f64,
    /// How strong each of the tones was lately when it was the strongest.
    used: [f64; TONES],
    /// The strongest tones that aren't counted there yet, as their letters haven't come out, and how strong they were.
    ahead: VecDeque<(usize, f64)>,
    /// For how many bits it did agree without a break, the letters in them, and how many bits likelier the latest of these
    /// are in a text than by chance.
    steady: i64,
    letters: Vec<u8>,
    text: f64,
    /// The transmission has ended, or here comes a picture: what was announced of it, and its first sample.
    over: bool,
    picture: Option<(Header, f64)>,
    pictures: usize,
}

/// How much faster or slower than ours the clock of a station is, from where its tones begin.
#[derive(Default)]
struct Clock {
    n: f64,
    x: f64,
    y: f64,
    xx: f64,
    xy: f64,
}

impl Clock {
    /// Tone number `x` is late by `y` samples.
    fn add(&mut self, x: f64, y: f64) {
        self.n += 1.0;
        self.x += x;
        self.y += y;
        self.xx += x * x;
        self.xy += x * y;
    }

    /// Samples that it is later with each tone; less than that is believed as long as it was heard only for a short time.
    fn late(&self, long: f64) -> f64 {
        let spread = self.xx - self.x * self.x / self.n.max(1.0);
        // clocks are right to some 30 millionths, a tone is found to a tenth of it
        let doubt = (0.1 * long).powi(2) / (30e-6 * long).powi(2);
        (self.xy - self.x * self.y / self.n.max(1.0)) / (spread + doubt)
    }
}

impl Reader {
    fn new(mode: &'static Mode, middle_hz: f64, at: f64, rate: f64) -> Reader {
        let long = rate / mode.baud;
        let n = long.round() as usize;
        let turn = |k: usize, i: usize| Complex64::from_polar(1.0, -TAU * (k as f64 - 7.5) * i as f64 / long);
        let turns = (0..TONES).flat_map(|k| (0..n).map(move |i| (k, i))).map(|(k, i)| turn(k, i)).map(|v| Complex32::new(v.re as f32, v.im as f32)).collect();
        let mut r = Reader {
            mode, middle_hz, rate, long, next: 0.0, n: 0, turns, last: VecDeque::new(), known: 0.0, clock: Clock::default(), soft: VecDeque::new(),
            trellis: Trellis::new(), bits: 0, register: 0, code: 1, agree: [0.0; 2], near: VecDeque::new(), held: VecDeque::new(), good: at, steady: 0, used: [0.0; TONES], ahead: VecDeque::new(), letters: Vec::new(), text: 0.0, over: false, picture: None, pictures: 0,
        };
        r.restart(at);
        r
    }

    /// Its tones begin anew at `at`, as after a picture.
    fn restart(&mut self, at: f64) {
        (self.next, self.n, self.bits, self.code, self.good, self.known) = (at, 0, 0, 1, at, 0.0);
        self.last.clear();
        self.clock = Clock::default();
        self.soft = vec![[0.0; BITS]; 3 * self.mode.depth + 1].into();
        self.trellis = Trellis::new();
        self.agree = [0.0; 2];
        self.near.clear();
        self.held.clear();
        self.letters.clear();
    }

    fn hz(&self, tone: usize) -> f64 {
        self.middle_hz + (tone as f64 - 7.5) * self.mode.baud
    }

    /// The letters in what is there and wasn't read yet, up to a picture.
    fn push(&mut self, s: Stretch) -> Vec<Letter> {
        let mut out = Vec::new();
        while !self.over && self.picture.is_none() && self.next + 1.3 * self.long + 2.0 < s.end() {
            let tones = self.tones(s);
            self.follow(s, &tones);
            for (bit, pair) in self.decode(&tones) {
                let letter = self.letter(bit, pair);
                // what seemed to come before a beginning was noise: the zeros before it and the delays take up to 235 bits
                if letter.is_some_and(|l| l.clear && l.byte == BEGINS) && self.steady < 256 {
                    out.clear();
                    self.text = FRAMED;
                }
                out.extend(letter);
            }
        }
        out
    }

    /// How strong each tone is in the time of the next one.
    fn tones(&self, s: Stretch) -> [f64; TONES] {
        let n = self.turns.len() / TONES;
        let turn = Complex64::from_polar(1.0, -TAU * self.middle_hz / self.rate);
        let mut phase = Complex64::new(1.0, 0.0);
        let x: Vec<Complex32> = s
            .from(self.next, n)
            .map(|v| {
                let x = phase * v as f64;
                phase *= turn;
                Complex32::new(x.re as f32, x.im as f32)
            })
            .collect();
        std::array::from_fn(|k| x.iter().zip(&self.turns[k * n..]).map(|(v, t)| v * t).sum::<Complex32>().norm() as f64)
    }

    /// Keeps to the time and the pitch by the tone before this one, when it is another one than those beside it.
    fn follow(&mut self, s: Stretch, tones: &[f64; TONES]) {
        let best = (0..TONES).max_by(|&a, &b| tones[a].total_cmp(&tones[b])).unwrap();
        let share = tones[best].powi(2) / tones.iter().map(|v| v * v).sum::<f64>().max(1e-30);
        self.last.push_back((best, share, self.next));
        self.ahead.push_back((best, tones[best].powi(2)));
        if self.ahead.len() > 3 * self.mode.depth + DEEP / 2 && let Some((tone, power)) = self.ahead.pop_front() {
            self.used.iter_mut().enumerate().for_each(|(k, v)| *v += (if k == tone { power } else { 0.0 } - *v) / LONG);
        }
        self.n += 1;
        self.next += self.long;
        if self.last.len() > 3 {
            self.last.pop_front();
        }
        let (Some(&(before, ..)), Some(&(tone, share, at)), 3) = (self.last.front(), self.last.get(1), self.last.len()) else { return };
        // in noise the strongest of them has a fifth
        let trust = ((share - 0.3) / 0.7).max(0.0);
        if trust == 0.0 {
            return;
        }
        self.known += trust;
        let part = trust * (1.0 / (self.known + 4.0)).max(0.03);
        let (hz, n) = (self.hz(tone), self.long.round() as usize);
        let halves = [0.0, 0.5].map(|p| s.tone(hz, at + p * self.long, n / 2));
        self.middle_hz += part * (halves[1] * halves[0].conj()).arg() / PI * self.mode.baud;
        if before == tone || best == tone {
            return;
        }
        // earlier and later by a quarter it is as strong as each other when the time is right
        let [early, late] = [-0.25, 0.25].map(|p| s.tone(hz, at + p * self.long, n).norm());
        let off = 0.75 * (late - early) / (late + early).max(1e-30) * self.long;
        self.clock.add(self.n as f64, at + off - self.n as f64 * self.long);
        self.next += part * off;
    }

    /// The bits that the next tone brings to an end.
    fn decode(&mut self, tones: &[f64; TONES]) -> Vec<(bool, [f32; 2])> {
        let most = |bit: usize, one: usize| (0..TONES).filter(|k| (k ^ k >> 1) >> (BITS - 1 - bit) & 1 == one).map(|k| tones[k]).fold(0.0, f64::max);
        self.soft.push_back(std::array::from_fn(|bit| (most(bit, 1) - most(bit, 0)) as f32));
        self.soft.pop_front();
        // the first bit of a tone was sent at once, the others each `depth` tones later than the one before
        let v: [f32; BITS] = std::array::from_fn(|bit| self.soft[bit * self.mode.depth][bit]);
        v.chunks_exact(2).filter_map(|p| self.trellis.push([p[0], p[1]])).collect()
    }

    /// Where tone number `n` began, or will.
    fn begins(&self, n: i64) -> f64 {
        self.next - (self.n - n) as f64 * self.long
    }

    fn agreement(&self) -> f64 {
        self.agree[0] / self.agree[1].max(1e-30)
    }

    /// A bit has come out, and perhaps the letter that ended `AROUND` bits ago is one.
    fn letter(&mut self, bit: bool, pair: [f32; 2]) -> Option<Letter> {
        self.bits += 1;
        self.register = self.register << 1 & 0x7f | u32::from(bit);
        let sent = coded(self.register);
        let agree: f32 = (0..2).map(|i| if sent[i] { pair[i] } else { -pair[i] }).sum();
        let now = [agree as f64, (pair[0].abs() + pair[1].abs()) as f64];
        self.agree.iter_mut().zip(now).for_each(|(v, now)| *v += (now - *v) / LONG);
        self.near.push_back(now);
        if self.near.len() > 2 * AROUND as usize {
            self.near.pop_front();
        }
        if self.agreement() > READ && self.bits as f64 > LONG {
            self.good = self.next;
        } else {
            self.text = 0.0;
            self.letters.clear();
        }
        self.steady = if self.agreement() > SURE { self.steady + 1 } else { 0 };
        // what is too long stays so
        self.code = self.code << 1 & 0xffff | u32::from(bit) | self.code & 0x8000;
        if self.code & 7 == 1 {
            let code = std::mem::replace(&mut self.code, 1) >> 1;
            self.held.extend(byte_of(code).map(|b| (self.bits, b)));
        }
        self.held.front().filter(|h| h.0 + AROUND <= self.bits)?;
        let (bit, byte) = self.held.pop_front()?;
        let mut halves = [[0.0; 2]; 2];
        self.near.iter().enumerate().for_each(|(i, v)| (0..2).for_each(|k| halves[i / AROUND as usize][k] += v[k]));
        let [a, b] = halves;
        let half = |x: [f64; 2], other: [f64; 2]| x[0] / x[1].max(FAINT * other[1]).max(1e-30);
        let clear = (a[0] + b[0]) / (a[1] + b[1]).max(1e-30) > CLEAR && half(a, b).min(half(b, a)) > HALF;
        if self.agreement() < READ || bit < AROUND {
            return None;
        }
        // the tone that it was sent with, and which half of it
        let (tone, half) = ((bit - 1) / 2 - 3 * self.mode.depth as i64, (bit - 1) % 2);
        if clear {
            self.text = (self.text + likelier(byte, self.letters.last().copied())).max(0.0);
            self.letters.push(byte);
            self.over = byte == ENDS;
        }
        if let Some(h) = Header::at_the_end_of(&self.letters) {
            self.letters.clear();
            let tones = tone + (half + 1 + self.mode.zeros as i64) / 2;
            self.picture = Some((h, self.begins(tones) + PROLOGUE_S * self.rate));
            self.pictures += 1;
        }
        Some(Letter { byte, clear, at: self.begins(tone).max(0.0) as u64 })
    }

    /// It is one: what it announced makes sense, or its letters agree with the code, and together they look like text.
    fn certain(&self) -> bool {
        let different = (32..127).filter(|c| self.letters.contains(c)).count();
        // as many tones as would have the same spread if all were as strong as each other
        let used = self.used.iter().sum::<f64>().powi(2) / self.used.iter().map(|v| v * v).sum::<f64>().max(1e-30);
        self.pictures > 0 || (self.steady >= STEADY && self.text > WRITTEN && different >= DIFFERENT && used > USED)
    }

    fn lost(&self) -> bool {
        self.next - self.good > LOST_S.max(4.0 * (3 * self.mode.depth) as f64 / self.mode.baud) * self.rate
    }
}

/// A picture, coming in or ended.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Picture {
    /// Counts up within a decoder.
    pub id: u32,
    pub mode: &'static str,
    /// The middle of its tones in the sound.
    pub middle_hz: f64,
    pub width: usize,
    pub rows: usize,
    /// As many as were announced.
    pub height: usize,
    pub open: bool,
    /// How long ago it began, s.
    pub age_s: f64,
}

/// A picture that is drawn as it comes.
struct Drawing {
    about: Picture,
    header: Header,
    /// Its first sample, samples a pixel, and the pitch between black and white.
    first: f64,
    pixel: f64,
    wide_hz: f64,
    filter: Vec<f32>,
    /// The shades line by line, as they were sent.
    shades: Vec<u8>,
    /// How even its strength was lately, and of each line whether it was.
    even: f64,
    there: Vec<bool>,
}

impl Drawing {
    fn new(id: u32, r: &Reader, header: Header, first: f64) -> Drawing {
        let about = Picture { id, mode: r.mode.name, middle_hz: r.middle_hz, width: header.width, rows: 0, height: header.height, open: true, age_s: 0.0 };
        let pixel = header.long as f64 / 8_000.0 * r.rate * (1.0 + r.clock.late(r.long) / r.long);
        let wide_hz = 15.0 * r.mode.baud;
        let cut = (0.5 * wide_hz + 0.35 * r.rate / pixel).min(0.45 * r.rate);
        Drawing { about, header, first, pixel, wide_hz, filter: lowpass(63, cut, r.rate), shades: Vec::new(), even: 1.0, there: Vec::new() }
    }

    fn begins(&self, line: usize) -> f64 {
        self.first + (line * self.header.width) as f64 * self.pixel
    }

    fn end(&self) -> f64 {
        self.begins(self.header.lines())
    }

    /// Draws the lines that are there; false when the picture is over.
    fn push(&mut self, s: Stretch) -> bool {
        const BESIDE: usize = 40;
        let width = self.header.width;
        loop {
            let line = self.shades.len() / width;
            let (a, b) = (self.begins(line), self.begins(line + 1));
            if line == self.header.lines() || self.even < GONE {
                self.about.open = false;
                self.cut();
            }
            if !self.about.open || b + BESIDE as f64 + 1.0 > s.end() {
                self.about.rows = self.shades.len() / width * self.header.height / self.header.lines();
                return self.about.open;
            }
            let from = a.floor() - BESIDE as f64;
            let n = (b - from).ceil() as usize + BESIDE;
            let turn = Complex64::from_polar(1.0, -TAU * self.about.middle_hz / s.rate);
            let mut phase = Complex64::new(1.0, 0.0);
            let x: Vec<Complex32> = s
                .from(from, n)
                .map(|v| {
                    let x = phase * v as f64;
                    phase *= turn;
                    Complex32::new(x.re as f32, x.im as f32)
                })
                .collect();
            let y = convolve_same(&x, &self.filter);
            // how far the phase went by each sample: over a pixel that is its pitch
            let mut sum = 0.0;
            let gone: Vec<f64> = std::iter::once(0.0)
                .chain(y.windows(2).map(|w| {
                    sum += (w[1] * w[0].conj()).arg() as f64;
                    sum
                }))
                .collect();
            let strength = || y[BESIDE..n - BESIDE].iter().map(|v| v.norm() as f64);
            let (mean, square) = (strength().sum::<f64>() / (n - 2 * BESIDE) as f64, strength().map(|v| v * v).sum::<f64>() / (n - 2 * BESIDE) as f64);
            let even = mean * mean / square.max(1e-30);
            self.there.push(even > DRAWN);
            self.even += (even - self.even) * ((b - a) / (GONE_S * s.rate)).min(1.0);
            let at = |t: f64| {
                let i = (t as usize).min(gone.len() - 2);
                gone[i] + (gone[i + 1] - gone[i]) * (t - i as f64)
            };
            for i in 0..width {
                let t = a - from + i as f64 * self.pixel;
                let hz = (at(t + self.pixel) - at(t)) / self.pixel * s.rate / TAU;
                self.shades.push((128.0 + 256.0 * hz / self.wide_hz).round().clamp(0.0, 255.0) as u8);
            }
        }
    }

    /// Leaves out the noise after its station was gone. A weak one is like noise all the time, and stays as it is.
    fn cut(&mut self) {
        // noise may look like a line, but hardly twice in three
        let last = self.there.windows(3).rposition(|w| w.iter().filter(|v| **v).count() > 1).map_or(0, |i| i + 3);
        if self.even < GONE || 2 * self.there.iter().filter(|v| **v).count() > last {
            self.shades.truncate(last * self.header.width);
        }
    }

    /// The rows so far, RGBA.
    fn image(&self) -> Vec<u8> {
        let w = self.header.width;
        let mut out = Vec::with_capacity(4 * w * self.about.rows);
        for y in 0..self.about.rows {
            for x in 0..w {
                let shade = |c: usize| if self.header.colour { self.shades[(3 * y + c) * w + x] } else { self.shades[y * w + x] };
                out.extend([shade(0), shade(1), shade(2), 255]);
            }
        }
        out
    }
}

pub struct Decoder {
    low: RealDecimator,
    rate: f64,
    /// The latest sound, how many samples were before it, and when a station was looked for.
    sound: Vec<f32>,
    gone: u64,
    looked: u64,
    reader: Option<Reader>,
    drawing: Option<Drawing>,
    drawn: VecDeque<Drawing>,
    next_id: u32,
    pages: Pages,
    /// The beginning of a letter that takes several bytes, and where letters were that weren't clear, until a clear one shows
    /// that the station is still there.
    bytes: Vec<u8>,
    doubtful: Vec<u64>,
}

impl Decoder {
    pub fn new(fs: f64) -> Decoder {
        let step = ((fs / RATE).round() as usize).max(1);
        let rate = fs / step as f64;
        Decoder {
            low: RealDecimator::new(lowpass(12 * step + 1, HIGHEST_HZ + 300.0, fs), step), rate, sound: Vec::new(), gone: 0, looked: 0, reader: None,
            drawing: None, drawn: VecDeque::new(), next_id: 0, pages: Pages::new("mfsk", rate, APART_HZ), bytes: Vec::new(),
            doubtful: Vec::new(),
        }
    }

    fn now(&self) -> u64 {
        self.gone + self.sound.len() as u64
    }

    pub fn push(&mut self, sound: &[f32]) {
        self.low.process(sound, &mut self.sound);
        if let Some(r) = self.reader.take() {
            self.go_on(r, Vec::new());
        }
        if self.reader.is_none() && (self.now() - self.looked) as f64 > LOOK_S * self.rate {
            self.looked = self.now();
            self.look();
        }
        let now = self.now();
        self.pages.tidy(now);
        let extra = self.sound.len().saturating_sub((KEPT_S * self.rate) as usize);
        self.sound.drain(..extra);
        self.gone += extra as u64;
    }

    /// Writes the letters of a station, then reads and draws what is there of it.
    fn go_on(&mut self, mut r: Reader, mut letters: Vec<Letter>) {
        let sound = std::mem::take(&mut self.sound);
        let s = Stretch { sound: &sound, gone: self.gone, rate: self.rate };
        let now = s.end() as u64;
        loop {
            if self.drawing.is_none() {
                letters.extend(r.push(s));
                self.write(&r, std::mem::take(&mut letters), now);
                let Some((header, first)) = r.picture.take() else { break };
                self.next_id += 1;
                self.drawing = Some(Drawing::new(self.next_id, &r, header, first));
            }
            let Some(mut d) = self.drawing.take() else { break };
            // the text goes on after it
            self.pages.of(r.middle_hz, r.mode.baud, now);
            d.about.age_s = (s.end() - d.first) / self.rate;
            if d.push(s) {
                self.drawing = Some(d);
                break;
            }
            // when one breaks off nobody knows where the text goes on
            r.restart(if d.shades.len() == d.header.lines() * d.header.width { d.end() } else { s.end() });
            self.keep(d);
        }
        self.sound = sound;
        if r.over {
            // what comes next is something else, and what was read isn't looked for again
            let read = ((r.next - self.gone as f64).max(0.0) as usize).min(self.sound.len());
            self.sound.drain(..read);
            self.gone += read as u64;
            self.doubtful.clear();
        } else {
            self.reader = (self.drawing.is_some() || !r.lost()).then_some(r);
        }
    }

    fn keep(&mut self, d: Drawing) {
        if d.about.rows > 0 {
            self.drawn.push_back(d);
        }
        if self.drawn.len() > KEEP {
            self.drawn.pop_front();
        }
    }

    fn write(&mut self, r: &Reader, letters: Vec<Letter>, now: u64) {
        if letters.is_empty() {
            return;
        }
        // another speed is another transmission
        if self.pages.texts(now).iter().any(|t| t.baud != r.mode.baud || (t.middle_hz - r.middle_hz).abs() >= APART_HZ) {
            self.pages.end(now);
            self.doubtful.clear();
        }
        let page = self.pages.of(r.middle_hz, r.mode.baud, now);
        let mut put = |c: Option<char>, at: u64| page.put(c, at, LINE_S * self.rate);
        for l in letters {
            if !l.clear {
                self.bytes.clear();
                self.doubtful.push(l.at);
                continue;
            }
            if !l.byte.is_ascii_control() {
                self.doubtful.drain(..).for_each(|at| put(None, at));
            }
            // text is in UTF-8, and older programs send Latin-1
            self.bytes.push(l.byte);
            match std::str::from_utf8(&self.bytes) {
                Ok(c) => c.chars().for_each(|c| put(Some(c), l.at)),
                Err(e) if e.error_len().is_none() => continue,
                Err(_) => (l.at..).zip(&self.bytes).for_each(|(at, &b)| put(Some(b as char), at)),
            }
            self.bytes.clear();
        }
    }

    /// Where the tones of each mode would be, if there is one: the share of the strongest, the mode, the middle and a time at
    /// which a tone begins.
    fn places(&self) -> Vec<(f64, &'static Mode, f64, f64)> {
        const STEPS: usize = 4;
        let from = self.sound.len().saturating_sub((LOOKED_AT_S * self.rate) as usize);
        let sound = &self.sound[from..];
        let mut out = Vec::new();
        for mode in &MODES {
            let long = self.rate / mode.baud;
            let size = 1usize << (4.0 * long).log2().round() as u32;
            let (bin, apart) = (self.rate / size as f64, size as f64 / long);
            let (n, step) = (long.round() as usize, long / STEPS as f64);
            let fft = FftPlanner::new().plan_fft_forward(size);
            let first = (LOWEST_HZ / bin) as usize;
            let last = ((HIGHEST_HZ - 15.0 * mode.baud) / bin) as usize;
            // the tones, with two more on either side
            let places: Vec<i64> = (-2..TONES as i64 + 2).map(|k| (k as f64 * apart).round() as i64).collect();
            let mut shares = vec![[0f64; STEPS]; last - first];
            let rows = ((sound.len() - n) as f64 / step) as usize;
            let mut x = vec![Complex32::default(); size];
            for row in 0..rows {
                let at = (row as f64 * step) as usize;
                x.fill(Complex32::default());
                x.iter_mut().zip(&sound[at..at + n]).for_each(|(x, v)| x.re = *v);
                fft.process(&mut x);
                let power: Vec<f32> = x[..size / 2].iter().map(|v| v.norm_sqr()).collect();
                for (i, share) in shares.iter_mut().enumerate() {
                    let tone = |k: usize| power.get((first as i64 + i as i64 + places[k]) as usize).copied().unwrap_or(0.0);
                    let all: f32 = (0..places.len()).map(tone).sum();
                    let most = (2..TONES + 2).map(tone).fold(0.0, f32::max);
                    share[row % STEPS] += (most / all.max(1e-20)) as f64;
                }
            }
            let count = (rows / STEPS).max(1) as f64;
            let mut best: Vec<(f64, usize, usize)> = Vec::new();
            for _ in 0..TRIED {
                let far = |i: usize| best.iter().all(|b| b.1.abs_diff(i) as f64 > 0.75 * apart);
                let all = shares.iter().enumerate().filter(|(i, _)| far(*i)).flat_map(|(i, s)| (0..STEPS).map(move |t| (s[t] / count, i, t)));
                best.extend(all.max_by(|a, b| a.0.total_cmp(&b.0)));
            }
            let place = |&(share, i, t): &(f64, usize, usize)| {
                let at = (self.gone + from as u64) as f64 + t as f64 * step;
                (share, mode, (first + i) as f64 * bin + 7.5 * mode.baud, at)
            };
            out.extend(best.iter().filter(|b| b.0 > ONE_TONE).map(place));
        }
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        out
    }

    fn look(&mut self) {
        if (self.sound.len() as f64) < 3.0 * self.rate {
            return;
        }
        let s = Stretch { sound: &self.sound, gone: self.gone, rate: self.rate };
        let mut best: Option<(Reader, Vec<Letter>)> = None;
        for (_, mode, middle, at) in self.places() {
            let long = self.rate / mode.baud;
            let before = ((at - self.gone as f64) / long).floor();
            let mut r = Reader::new(mode, middle, at - before * long, self.rate);
            let letters = r.push(s);
            if r.certain() && best.as_ref().is_none_or(|b| b.0.agreement() < r.agreement()) {
                best = Some((r, letters));
            }
        }
        if let Some((r, letters)) = best {
            self.go_on(r, letters);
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

    /// The pictures: the last ones that have ended, and one that is coming in.
    pub fn pictures(&self) -> Vec<Picture> {
        self.drawn.iter().chain(&self.drawing).filter(|d| d.about.rows > 0).map(|d| d.about.clone()).collect()
    }

    /// The rows of a picture so far, RGBA.
    pub fn picture(&self, id: u32) -> Option<Vec<u8>> {
        self.drawn.iter().chain(&self.drawing).find(|d| d.about.id == id).map(Drawing::image)
    }

    /// The listening is over: so are the texts and the picture.
    pub fn end(&mut self) {
        self.reader = None;
        if let Some(mut d) = self.drawing.take() {
            d.about.open = false;
            self.keep(d);
        }
        self.pages.end(self.now());
    }
}

/// A station for the demo and the tests: what it sends one after another, again and again, as tones and how long each is.
pub struct Sender {
    /// The pitch of each piece, none for silence, and where in the whole it ends, s.
    pieces: Vec<(Option<f64>, f64)>,
    middle_hz: f64,
    fs: f64,
    /// Samples so far of this round, and the piece that is on.
    n: u64,
    at: usize,
    phase: f64,
}

impl Sender {
    /// `middle_hz`: halfway between its lowest and its highest tone.
    pub fn new(middle_hz: f64, fs: f64) -> Sender {
        Sender { pieces: Vec::new(), middle_hz, fs, n: 0, at: 0, phase: 0.0 }
    }

    pub fn seconds(&self) -> f64 {
        self.pieces.last().map_or(0.0, |p| p.1)
    }

    fn piece(&mut self, hz: Option<f64>, seconds: f64) {
        let end = self.seconds() + seconds;
        self.pieces.push((hz.map(|hz| self.middle_hz + hz), end));
    }

    pub fn pause(mut self, seconds: f64) -> Self {
        self.piece(None, seconds);
        self
    }

    /// The tones of a transmission of `text`.
    pub fn say(self, mode: &'static Mode, text: &str) -> Self {
        let bits = std::iter::repeat_n(false, mode.zeros / 3).chain(spelled(format!("\r\u{2}\r{text}\r\u{4}\r").as_bytes()));
        self.bits(mode, bits.collect())
    }

    /// The same with a picture after the text, `rgb` or grey, and `long` samples a pixel (8, 4 or 2).
    pub fn show(self, mode: &'static Mode, text: &str, (width, height): (usize, usize), pixels: &[u8], long: usize) -> Self {
        let colour = pixels.len() == 3 * width * height;
        let header = format!("Pic:{width}x{height}{}{};", if colour { "C" } else { "" }, if long == 8 { String::new() } else { format!("p{long}") });
        let bits = std::iter::repeat_n(false, mode.zeros / 3).chain(spelled(format!("\r\u{2}\r{text}\n{header}").as_bytes()));
        let mut s = self.bits(mode, bits.collect());
        let wide = 15.0 * mode.baud;
        s.piece(Some(-0.5 * wide), PROLOGUE_S);
        for row in pixels.chunks(if colour { 3 * width } else { width }) {
            for c in 0..if colour { 3 } else { 1 } {
                for &v in row.iter().skip(c).step_by(if colour { 3 } else { 1 }) {
                    s.piece(Some(wide * (v as f64 - 128.0) / 256.0), long as f64 / 8_000.0);
                }
            }
        }
        s
    }

    /// `bits`, a 1 that ends the last letter, and the zeros after it.
    fn bits(mut self, mode: &'static Mode, bits: Vec<bool>) -> Self {
        let all = bits.into_iter().chain([true]).chain(std::iter::repeat_n(false, mode.zeros));
        let mut register = 0;
        let mut sent = Vec::new();
        for b in all {
            register = register << 1 & 0x7f | u32::from(b);
            sent.extend(coded(register));
        }
        for n in 0..sent.len() / BITS {
            let bit = |i: usize| n.checked_sub(i * mode.depth).is_some_and(|n| sent[n * BITS + i]);
            let gray = (0..BITS).fold(0usize, |v, i| v << 1 | usize::from(bit(i)));
            let tone = (0..TONES).find(|k| k ^ k >> 1 == gray).unwrap();
            self.piece(Some((tone as f64 - 7.5) * mode.baud), 1.0 / mode.baud);
        }
        self
    }

    /// The angle of the next samples; none where it is silent.
    pub fn next(&mut self, n: usize) -> Vec<Option<f64>> {
        (0..n)
            .map(|_| {
                let t = self.n as f64 / self.fs;
                self.n += 1;
                while self.at < self.pieces.len() && self.pieces[self.at].1 <= t {
                    self.at += 1;
                }
                if self.at == self.pieces.len() {
                    (self.at, self.n) = (0, 1);
                }
                let hz = self.pieces[self.at].0;
                self.phase = (self.phase + TAU * hz.unwrap_or(0.0) / self.fs) % TAU;
                hz.map(|_| self.phase)
            })
            .collect()
    }
}

/// The bits of a text.
fn spelled(text: &[u8]) -> Vec<bool> {
    text.iter().flat_map(|&b| (0..32 - CODES[b as usize].leading_zeros()).rev().map(move |i| CODES[b as usize] >> i & 1 == 1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::{Rng, drift};
    use crate::receiver::{Mode as Way, Receiver, Squelch};

    const FS: f64 = 24e3;
    const NEWS: &str = "Welcome to a made up programme of text and pictures by radio.\nIt is sent on Saturdays, in MFSK32, and this café plays 21 tunes.\nPlease send reports to nobody@example.org. 73!";

    /// What is read of all that `tx` sends, `snr_db` over the noise in 3 kHz.
    fn heard(tx: &mut Sender, snr_db: f64, chunk: usize, seed: u64) -> Decoder {
        let mut d = Decoder::new(FS);
        let mut g = Rng(seed);
        let sigma = 0.3 * 10f64.powf(-snr_db / 20.0) / 2f64.sqrt() * (FS / 2.0 / 3e3).sqrt();
        for _ in 0..(tx.seconds() * FS) as usize / chunk {
            let x: Vec<f32> = tx.next(chunk).iter().map(|p| p.map_or(0.0, |p| 0.3 * p.sin() as f32) + sigma as f32 * g.gauss()).collect();
            d.push(&x);
        }
        d
    }

    fn texts(mut d: Decoder) -> Vec<Text> {
        d.end();
        d.take()
    }

    #[test]
    fn the_codes() {
        // from the table of the specification
        for (c, code) in [(' ', 0b100), ('e', 0b1000), ('t', 0b1100), ('A', 0b10111100), ('0', 0b11100000), ('B', 0b100000000), ('~', 0b1011110000), ('\n', 0b11110100000), ('\0', 0b11101011100)] {
            assert_eq!(CODES[c as usize], code, "{c:?}");
        }
        assert_eq!((CODES[255], CODES[127], CODES[159]), (0b11101011000, 0b101010000000, 0b101101111100));
        assert_eq!(spelled(b"e t").iter().map(|b| if *b { '1' } else { '0' }).collect::<String>(), "10001001100");
        assert!(CODES.iter().enumerate().all(|(i, c)| byte_of(*c) == Some(i as u8)));
    }

    #[test]
    fn announcements() {
        let h = |s: &str| Header::at_the_end_of(s.as_bytes()).map(|h| (h.width, h.height, h.colour, h.long));
        assert_eq!(h("Sending Pic:300x200C;"), Some((300, 200, true, 8)));
        assert_eq!(h("Pic:98x119Cp4;"), Some((98, 119, true, 4)));
        assert_eq!(h("Pic:64x48p2;"), Some((64, 48, false, 2)));
        for bad in ["Pic:300x200C", "Pic:300x200;x;", "Pic:0x200;", "Pic:300x;", "Pic:300x2o0;", "Pic:5000x20;", "Pic:4000x4000C;", "Pic:30x20Cp3;", "Pic:+3x20;", "300x200;"] {
            assert_eq!(h(bad), None, "{bad}");
        }
    }

    #[test]
    fn each_mode_from_the_first_letter() {
        for mode in &MODES {
            let mut tx = Sender::new(1_507.0, FS).pause(1.3).say(mode, NEWS).pause(7.0);
            let got = texts(heard(&mut tx, 10.0, 2_400, 3));
            assert_eq!(got.len(), 1, "{} {got:?}", mode.name);
            assert_eq!((got[0].text.trim(), got[0].lost, got[0].baud, got[0].kind), (NEWS, 0, mode.baud, "mfsk"), "{}", mode.name);
            assert!((got[0].middle_hz - 1_507.0).abs() < 0.03 * mode.baud, "{} at {}", mode.name, got[0].middle_hz);
        }
    }

    /// How far a picture is from what was sent, on average, in shades of 256.
    fn far(got: &[u8], sent: &[u8]) -> f64 {
        let got = got.chunks_exact(4).flat_map(|p| &p[..3]);
        got.zip(sent).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / sent.len() as f64
    }

    fn grey(rgb: &[u8]) -> Vec<u8> {
        rgb.chunks_exact(3).map(|p| ((p[0] as u32 + p[1] as u32 + p[2] as u32) / 3) as u8).collect()
    }

    #[test]
    fn a_programme_in_an_ordinary_broadcast() {
        // a carrier with the sound on both sides of it, as strong as a station with a fair signal, and clocks that differ
        let fs = 96e3;
        let (size, picture) = ((120, 60), crate::sstv::view(120, 60));
        let mut tx = Sender::new(1_500.0, fs)
            .pause(2.0)
            .show(mode_of("MFSK32").unwrap(), "This is made up radio in MFSK32.\nNow a picture of the sun over some hills:", size, &picture, 8)
            .say(mode_of("MFSK32").unwrap(), "And now the same news in another mode.")
            .pause(3.0)
            .say(mode_of("MFSK64").unwrap(), NEWS)
            .pause(2.0);
        let x: Vec<Complex32> = tx.next((tx.seconds() * fs) as usize).iter().map(|p| Complex32::new(0.2 * (1.0 + 0.8 * p.map_or(0.0, |p| p.sin() as f32)), 0.0)).collect();
        let x = drift(&x, 50.0);
        let mut g = Rng(11);
        let mut turn = 0.0f64;
        let mut rx = Receiver::new(fs, 20e3, Way::Am, 8_000.0, Squelch::Off);
        let mut d = Decoder::new(rx.audio_rate);
        for part in x.chunks(9_600) {
            let iq: Vec<Complex32> = part
                .iter()
                .map(|v| {
                    turn = (turn + TAU * 20_013.0 / fs) % TAU;
                    v * Complex32::from_polar(1.0, turn as f32) + Complex32::new(g.gauss(), g.gauss()) * 0.05
                })
                .collect();
            d.push(&rx.process(&iq));
        }
        d.end();
        let [p] = &d.pictures()[..] else { panic!("{:?}", d.pictures()) };
        assert_eq!((p.mode, p.width, p.rows, p.height, p.open), ("MFSK32", 120, 60, 60, false));
        let far = far(&d.picture(p.id).unwrap(), &picture);
        assert!(far < 12.0, "{far}");
        let got = d.take();
        assert_eq!(got.iter().map(|t| (t.baud, t.lost)).collect::<Vec<_>>(), [(31.25, 0), (62.5, 0)], "{got:?}");
        assert!(got[0].text.starts_with("This is made up radio in MFSK32.\nNow a picture") && got[0].text.contains("Pic:120x60C;\nAnd now the same news in another mode."), "{:?}", got[0].text);
        assert_eq!(got[1].text.trim(), NEWS);
    }

    #[test]
    fn pictures_in_every_mode() {
        let (size, rgb) = ((80, 40), crate::sstv::view(80, 40));
        for (mode, colour, long) in [("MFSK16", false, 8), ("MFSK32", true, 8), ("MFSK64", true, 4), ("MFSK64", false, 8), ("MFSK128", true, 4), ("MFSK128", true, 2)] {
            let sent = if colour { rgb.clone() } else { grey(&rgb) };
            let mut tx = Sender::new(1_490.0, FS).pause(1.0).show(mode_of(mode).unwrap(), "A picture comes after this text.", size, &sent, long).pause(1.0);
            let mut d = heard(&mut tx, 25.0, 1_200, 8);
            d.end();
            let p = &d.pictures()[0];
            let sent = if colour { sent } else { sent.iter().flat_map(|v| [*v; 3]).collect() };
            let far = far(&d.picture(p.id).unwrap(), &sent);
            println!("{mode} {colour} {long}: {far:.1}");
            assert!(p.rows == 40 && far < 16.0, "{mode} {colour} {long}: {far} {p:?}");
        }
    }

    #[test]
    fn a_picture_that_breaks_off() {
        let (size, rgb) = ((100, 100), crate::sstv::view(100, 100));
        let mut tx = Sender::new(1_500.0, FS).pause(1.0).show(mode_of("MFSK32").unwrap(), "A picture comes after this text.", size, &rgb, 8);
        let (mut d, mut g) = (Decoder::new(FS), Rng(3));
        for i in 0..600 {
            let on = i < 180;
            let x: Vec<f32> = tx.next(2_400).iter().map(|p| if on { 0.3 * p.unwrap_or(0.0).sin() as f32 } else { 0.0 } + 0.05 * g.gauss()).collect();
            d.push(&x);
        }
        let [p] = &d.pictures()[..] else { panic!("{:?}", d.pictures()) };
        assert!(!p.open && p.rows > 20 && p.rows < 60, "{p:?}");
    }

    #[test]
    fn an_amateur_in_a_sideband() {
        let fs = 240e3;
        for (way, side) in [(Way::Usb, 1.0), (Way::Lsb, -1.0)] {
            let mut tx = Sender::new(900.0, fs).pause(1.5).say(mode_of("MFSK16").unwrap(), "CQ CQ CQ de Q0TEST Q0TEST Q0TEST pse k").pause(3.0);
            let x: Vec<Complex32> = tx.next((tx.seconds() * fs) as usize).iter().map(|p| p.map_or(Complex32::default(), |p| Complex32::from_polar(0.2, side * p as f32))).collect();
            let mut x = drift(&x, 20.0);
            let (mut g, mut turn) = (Rng(7), 0.0f64);
            x.iter_mut().for_each(|v| {
                turn = (turn + TAU * 30e3 / fs) % TAU;
                *v = *v * Complex32::from_polar(1.0, turn as f32) + Complex32::new(g.gauss(), g.gauss()) * 1.5;
            });
            let mut rx = Receiver::new(fs, 30e3, way, 2_700.0, Squelch::Off);
            let mut d = Decoder::new(rx.audio_rate);
            x.chunks(12_000).for_each(|c| d.push(&rx.process(c)));
            let got = texts(d);
            assert!(got.len() == 1 && got[0].text.trim() == "CQ CQ CQ de Q0TEST Q0TEST Q0TEST pse k", "{way:?} {got:?}");
        }
    }

    #[test]
    fn a_fade_is_one_text_with_a_gap() {
        let mut tx = Sender::new(1_500.0, FS).pause(1.0).say(mode_of("MFSK32").unwrap(), &NEWS.repeat(3));
        let (mut d, mut g) = (Decoder::new(FS), Rng(2));
        for i in 0..(10.0 * tx.seconds()) as usize + 40 {
            let level = if (150..230).contains(&i) { 0.0 } else { 0.3 };
            let x: Vec<f32> = tx.next(2_400).iter().map(|p| level * p.unwrap_or(0.0).sin() as f32 + 0.05 * g.gauss()).collect();
            d.push(&x);
        }
        let got = texts(d);
        assert!(got.len() == 1 && got[0].text.starts_with("Welcome to a made up") && got[0].text.trim_end().ends_with("73!"), "{got:?}");
        assert!(crate::rtty::right(&NEWS.repeat(3), &got[0].text) > 0.6, "{got:?}");
    }

    #[test]
    fn nothing_from_anything_else() {
        let mut sounds = crate::written::sounds::others(FS);
        let n = (40.0 * FS) as usize;
        let mut g = Rng(12);
        // a tune of chords, one of single notes, and what else has many tones
        for (name, each_s, notes) in [("chords", 0.4, 3), ("a tune", 0.12, 1), ("a fast tune", 0.0625, 1), ("a faster one", 0.032, 1)] {
            let tune: Vec<Vec<f64>> = (0..(40.0 / each_s) as usize + 1).map(|_| (0..notes).map(|_| 440.0 * 2f64.powf((g.gauss() as f64 * 8.0).round() / 12.0)).collect()).collect();
            let note = |i: usize| tune[(i as f64 / FS / each_s) as usize].iter().map(|hz| (TAU * hz * i as f64 / FS).sin()).sum::<f64>();
            sounds.push((name.to_string(), (0..n).map(|i| 0.1 * note(i) as f32 + 0.005 * g.gauss()).collect()));
        }
        let mut link = crate::ale::Sender::new(&["Q4TEST>Q5TEST", "Q5TEST>Q4TEST"], 6, 1.5, FS);
        sounds.push(("ALE".to_string(), link.next(n, 0.0).iter().map(|p| p.map_or(0.0, |p| 0.1 * p.sin() as f32) + 0.01 * g.gauss()).collect()));
        // tones like its own that carry nothing
        for mode in &MODES {
            let mut tones = Sender::new(1_500.0, FS);
            (0..(40.0 * mode.baud) as usize).for_each(|_| tones.piece(Some(((g.gauss() as f64 * 5.0).round().clamp(-7.0, 7.0) + 0.5) * mode.baud), 1.0 / mode.baud));
            sounds.push((format!("{} by chance", mode.name), tones.next(n).iter().map(|p| 0.3 * p.unwrap_or(0.0).sin() as f32 + 0.01 * g.gauss()).collect()));
        }
        let mut wrong = Vec::new();
        for (name, x) in sounds {
            let mut d = Decoder::new(FS);
            x.chunks(2_400).for_each(|c| d.push(c));
            d.end();
            wrong.extend(d.take().iter().map(|t| format!("{name}: {} Bd {:?}", t.baud, t.text)));
            assert!(d.pictures().is_empty());
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    #[ignore = "how long it takes, by hand"]
    fn how_fast() {
        let mut g = Rng(1);
        let noise: Vec<f32> = (0..(60.0 * FS) as usize).map(|_| 0.2 * g.gauss()).collect();
        let t = std::time::Instant::now();
        let mut d = Decoder::new(FS);
        noise.chunks(2_400).for_each(|c| d.push(c));
        println!("a minute of noise: {:.2?}", t.elapsed());
        let mut tx = Sender::new(1_500.0, FS).say(mode_of("MFSK128").unwrap(), &NEWS.repeat(20));
        let x: Vec<f32> = tx.next((60.0 * FS) as usize).iter().map(|p| 0.3 * p.unwrap_or(0.0).sin() as f32 + 0.05 * g.gauss()).collect();
        let t = std::time::Instant::now();
        let mut d = Decoder::new(FS);
        x.chunks(2_400).for_each(|c| d.push(c));
        println!("a minute of MFSK128: {:.2?}", t.elapsed());
    }

    #[test]
    #[ignore = "how weak it may be, by hand"]
    fn how_weak() {
        for mode in &MODES {
            for snr in [6.0, 3.0, 0.0, -2.0, -4.0, -6.0, -8.0, -10.0, -12.0, -14.0] {
                let all: Vec<f64> = (0..4)
                    .map(|seed| {
                        let got = texts(heard(&mut Sender::new(1_507.0, FS).pause(1.3).say(mode, NEWS).pause(6.0), snr, 2_400, seed));
                        let text: String = got.iter().map(|t| t.text.as_str()).collect();
                        crate::rtty::right(NEWS, &text)
                    })
                    .collect();
                println!("{} {snr} dB: {:.0?}", mode.name, all.iter().map(|v| 100.0 * v).collect::<Vec<_>>());
            }
        }
    }
    #[test]
    #[ignore = "what noise does to a picture, by hand"]
    fn pictures_in_noise() {
        let (size, rgb) = ((120, 60), crate::sstv::view(120, 60));
        for (mode, long) in [("MFSK32", 8), ("MFSK64", 4)] {
            for snr in [30.0, 20.0, 10.0, 6.0, 3.0, 0.0, -3.0] {
                let mut tx = Sender::new(1_500.0, FS).pause(1.0).show(mode_of(mode).unwrap(), "A picture comes after this text.", size, &rgb, long).pause(20.0);
                let d = heard(&mut tx, snr, 2_400, 4);
                match &d.pictures()[..] {
                    [p] => println!("{mode} {snr} dB: {} rows, {:.1} off", p.rows, far(&d.picture(p.id).unwrap(), &rgb)),
                    other => println!("{mode} {snr} dB: {} pictures", other.len()),
                }
            }
        }
    }

    #[test]
    #[ignore = "what is read from noise around a station, by hand"]
    fn around_a_station() {
        for (i, mode) in MODES.iter().enumerate() {
            for snr in [20.0, 6.0, 0.0, -4.0 - 2.0 * (3 - i) as f64] {
                let (mut more, mut lost) = (0, 0);
                for seed in 0..8 {
                    let mut tx = Sender::new(1_500.0, FS).pause(9.0).say(mode, NEWS).pause(14.0);
                    let got: String = texts(heard(&mut tx, snr, 2_400, seed)).iter().map(|t| format!("{}|", t.text)).collect();
                    let n = got.trim_matches(['|', '\n']).chars().count();
                    more += n.saturating_sub(NEWS.chars().count());
                    lost += usize::from(!got.contains(NEWS));
                }
                println!("{} {snr} dB: {more} letters too many in 8, {lost} not whole", mode.name);
            }
        }
    }}
