//! NAVTEX: warnings, forecasts and rescue calls that coast stations broadcast to all ships, as text. On 518 kHz in
//! English all over the world, on 490 and 4209.5 kHz in the language of the country, and in the same form on the
//! channels of maritime safety information on short waves. After ITU-R M.540 (the format) and M.476 (the code, and its
//! mode B), and the IMO NAVTEX Manual (what the letters of a message's name mean).
//!
//! 100 bit/s, the carrier moving by 170 Hz, B (the higher one) and Y. Seven bits a character, four of them B. Each
//! character is sent twice, the second time (RX) after four others, 280 ms later than the first (DX), so a crackle seldom
//! takes both. Before a message, and between two, the DX and RX places hold a phasing signal each.
//!
//! The way in: the strength of tones 17 Hz apart over a bit, for a radio that is some way off; the frequency, the bit and
//! the place of a character where the second copies agree with the first and the characters have four B; then both copies
//! of a character added up, and the four strongest bits of the sum. A character that isn't clear is lost, shown as `*`.
//!
//! Only broadcasts to everybody are read. A call to one station (the selective mode B) has its bits the other way round
//! and is not looked for, nor is anything outside the channels of safety information.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;

const BAUD: f64 = 100.0;
/// From the middle to either tone.
const SHIFT_HZ: f64 = 85.0;
/// Between the tones that are measured: a tenth of the way from Y to B.
const STEP_HZ: f64 = 2.0 * SHIFT_HZ / STEPS as f64;
const STEPS: usize = 10;

/// NAVTEX, and the channels of maritime safety information on short waves (Radio Regulations, Appendix 15).
pub const CHANNELS_HZ: [f64; 11] =
    [490e3, 518e3, 4209.5e3, 4210e3, 6314e3, 8416.5e3, 12_579e3, 16_806.5e3, 19_680.5e3, 22_376e3, 26_100.5e3];

/// How far off a channel a station is looked for: a station keeps to 10 Hz, a radio's clock to 30 millionths. No further
/// than halfway to the next channel.
fn reach_hz(hz: f64) -> f64 {
    (20.0 + 30e-6 * hz).min(240.0)
}

/// What a channel is brought down to, about, Hz.
const RATE: f64 = 1600.0;
const MIDDLE_RATE: f64 = 32_000.0;

/// This many times the usual power is a crackle.
const CRACKLE: f32 = 12.0;

/// Bits in a pair of characters, one DX and one RX.
const PAIR: usize = 14;
/// Bits from a character to its second copy.
const LATER: usize = 35;
/// Pairs that a station is recognised by, and the bits they take.
const PAIRS: usize = 20;
const LOOKED_AT: usize = PAIRS * PAIR + LATER + 7;
/// How much of the tones' strength is kept, s.
const KEPT_S: f64 = 4.5;
/// How often a station is looked for, s.
const LOOK_S: f64 = 0.5;
/// How well the bits have to be those of the phasing signals, 1 all of them.
const PHASING_FITS: f32 = 0.55;
/// How well the second copies have to agree with the first, weighed by how well the characters have four B.
const COPIES_FIT: f32 = 0.42;
/// How far the runner-up of a character has to be for the clock, the frequency and the station itself to go by it; 3 when
/// all is clean, and one in twenty in noise alone.
const CLEAR: f32 = 0.75;
/// How far for it to be printed: at 5 dB for a bit 98 % of those just over it are right, at 7 dB nearly all.
const READ: f32 = 0.45;
/// How far for what moves the paper and changes the case. A shift missed would spoil the characters after it, not only its
/// own.
const GUESS: f32 = 0.3;
/// With more than this part of the characters not clear there is no station.
const NOISE: f32 = 0.7;
/// After this long without one it is gone, not only faded, s.
const GONE_S: f64 = 12.0;

/// Table 1 of M.476 in its order, then the signals alpha, the repetition and beta of Table 2. The first bit sent first.
const WORDS: [&[u8; 7]; 35] = [
    b"BBBYYYB", b"YBYYBBB", b"BYBBBYY", b"BBYYBYB", b"YBBYBYB", b"BBYBBYY", b"BYBYBBY", b"BYYBYBB", b"BYBBYYB", b"BBBYBYY", b"YBBBBYY",
    b"BYBYYBB", b"BYYBBBY", b"BYYBBYB", b"BYYYBBB", b"BYBBYBY", b"YBBBYBY", b"BYBYBYB", b"BBYBYYB", b"YYBYBBB", b"YBBBYYB", b"YYBBBBY",
    b"BBBYYBY", b"YBYBBBY", b"BBYBYBY", b"BBYYYBB", b"YYYBBBB", b"YYBBYBB", b"YBYBBYB", b"YBBYBBY", b"YYBBBYB", b"YBYBYBB", b"BBBBYYY",
    b"YBBYYBB", b"BBYYBBY",
];
const CR: u8 = 26;
const LF: u8 = 27;
const LETTERS: u8 = 28;
const FIGURES: u8 = 29;
const SPACE: u8 = 30;
/// Phasing signal 1, in the RX place; in the DX one, it ends the transmission.
const ALPHA: u8 = 32;
/// Phasing signal 2, in the DX place.
const REPEAT: u8 = 33;
/// The figure case; a space where there is none, or a bell or a question of who is there.
const FIGURE_CASE: &[u8; 26] = b"-?: 3   8 ().,9014'57=2/6+";

/// The bits of a word that are B, the first one lowest.
const fn mask(word: &[u8; 7]) -> u8 {
    let (mut m, mut i) = (0, 0);
    while i < 7 {
        if word[i] == b'B' {
            m |= 1 << i;
        }
        i += 1;
    }
    m
}

const fn masks() -> [u8; 35] {
    let (mut m, mut i) = ([0; 35], 0);
    while i < 35 {
        m[i] = mask(WORDS[i]);
        i += 1;
    }
    m
}
const MASKS: [u8; 35] = masks();

/// Which character a word is, by its bits.
const fn by_mask() -> [u8; 128] {
    let (mut t, mut i) = ([255; 128], 0);
    while i < 35 {
        t[MASKS[i] as usize] = i as u8;
        i += 1;
    }
    t
}
const BY_MASK: [u8; 128] = by_mask();

/// 1 for a B, −1 for a Y.
fn sign(mask: u8, bit: usize) -> f32 {
    if mask >> bit & 1 == 1 { 1.0 } else { -1.0 }
}

/// A message, or what was heard of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Message {
    pub hz: f64,
    /// The station's letter, the subject's and two digits: "FA01". None when the beginning was missed or not clear.
    pub id: Option<String>,
    /// `*` for a character lost, no more than three in a row.
    pub text: String,
    /// When it began and when its last character came, s of the stream.
    pub at_s: f64,
    pub last_s: f64,
    /// Characters, and how many of them were lost.
    pub chars: u32,
    pub lost: u32,
    /// Still being sent.
    pub open: bool,
    /// Heard from its name to its end.
    pub whole: bool,
}

/// A station on the air now.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Sender {
    pub hz: f64,
    /// How far off the channel it is, with the radio's own error.
    pub off_hz: f64,
    /// Between messages.
    pub phasing: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    pub on_air: Vec<Sender>,
    pub messages: Vec<Message>,
}

/// More messages than this are not kept: they are the app's by then.
const MOST: usize = 60;

/// Every channel in a stream, listened to at once.
pub struct Listener {
    fs: f64,
    samples: u64,
    channels: Vec<Channel>,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, center_hz: f64) -> Self {
        let channels = CHANNELS_HZ.iter().filter(|hz| (*hz - center_hz).abs() < 0.46 * fs).map(|&hz| Channel::new(fs, center_hz, hz)).collect();
        Self { fs, samples: 0, channels, summary: Summary::default() }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    /// New samples; returns how many characters were read in them.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let mut read = 0;
        for c in &mut self.channels {
            read += c.push(iq, &mut self.summary.messages);
        }
        let messages = &mut self.summary.messages;
        messages.drain(..messages.len().saturating_sub(MOST));
        self.summary.on_air = self.channels.iter().filter_map(Channel::sender).collect();
        read
    }
}

/// The strength of a tone over the last bit, sample by sample.
struct Tone {
    turn: Complex64,
    at: Complex64,
    /// The bit's samples, turned.
    bit: VecDeque<Complex64>,
    sum: Complex64,
    strength: Vec<f32>,
}

impl Tone {
    fn new(hz: f64, rate: f64, len: usize) -> Self {
        let bit = VecDeque::from(vec![Complex64::default(); len]);
        Self { turn: Complex64::from_polar(1.0, -TAU * hz / rate), at: Complex64::new(1.0, 0.0), bit, sum: Complex64::default(), strength: Vec::new() }
    }

    fn push(&mut self, z: &[Complex32]) {
        for v in z {
            let x = Complex64::new(v.re as f64, v.im as f64) * self.at;
            self.at *= self.turn;
            self.sum += x - self.bit.pop_front().unwrap_or_default();
            self.bit.push_back(x);
            self.strength.push(self.sum.norm() as f32);
        }
        self.at /= self.at.norm();
        self.sum = self.bit.iter().sum();
    }
}

/// Where a station is: its lower tone, and the sample at which the first bit of a DX character ends.
#[derive(Clone, Copy, Debug)]
struct Place {
    tone: usize,
    at: f64,
    /// How well it fits, times its strength.
    score: f32,
}

struct Lock {
    tone: usize,
    /// The first bit of the next DX character ends at this sample of all.
    at: f64,
    /// What both tones together come to, about.
    level: f32,
    /// How many of the last characters weren't clear, 0–1.
    unclear: f32,
    /// The last sample at which most were.
    well_at: f64,
    /// The strength at this frequency and at its neighbours', lately.
    eyes: [f32; 3],
    phasing: u32,
}

struct Channel {
    hz: f64,
    /// Samples taken at a time.
    piece: usize,
    mixer: Mixer,
    first: ComplexDecimator,
    second: ComplexDecimator,
    middle: Vec<Complex32>,
    /// The usual power there, and how fast it is learnt.
    usual: f32,
    learns: f32,
    rate: f64,
    /// Samples in a bit.
    bit: f64,
    late_s: f64,
    tones: Vec<Tone>,
    /// Samples dropped from the front of the tones' strength.
    gone: u64,
    looked: u64,
    lock: Option<Lock>,
    reader: Reader,
}

impl Channel {
    fn new(fs: f64, center_hz: f64, hz: f64) -> Self {
        let a = ((fs / MIDDLE_RATE).round() as usize).max(1);
        let fs1 = fs / a as f64;
        let b = ((fs1 / RATE).round() as usize).max(1);
        let rate = fs1 / b as f64;
        // broadcasters of medium waves are next door: nothing of them may fold into the channel
        let first = lowpass(8 * a, 0.5 * fs1, fs);
        let reach = reach_hz(hz);
        let second = lowpass((3.3 * fs1 / 150.0) as usize, reach + SHIFT_HZ + 120.0, fs1);
        let late_s = (first.len() - 1) as f64 / 2.0 / fs + (second.len() - 1) as f64 / 2.0 / fs1;
        let bit = rate / BAUD;
        let side = (reach / STEP_HZ).ceil() as i32;
        let half = STEPS as i32 / 2;
        let tones = (-side - half..=side + half).map(|k| Tone::new(k as f64 * STEP_HZ, rate, bit.round() as usize)).collect();
        Self {
            hz,
            piece: (fs / 4.0) as usize,
            mixer: Mixer::new(hz - center_hz, fs),
            first: ComplexDecimator::new(first, a),
            second: ComplexDecimator::new(second, b),
            middle: Vec::new(),
            usual: 0.0,
            learns: (1.0 / (0.05 * fs1)) as f32,
            rate,
            bit,
            late_s,
            tones,
            gone: 0,
            looked: 0,
            lock: None,
            reader: Reader { hz, ..Reader::default() },
        }
    }

    fn sender(&self) -> Option<Sender> {
        let l = self.lock.as_ref()?;
        let middle = (self.tones.len() - 1) as f64 / 2.0;
        // a station that has just gone quiet isn't on the air, though its place is kept
        (l.unclear < 0.6).then(|| Sender { hz: self.hz, off_hz: ((l.tone + STEPS / 2) as f64 - middle) * STEP_HZ, phasing: l.phasing > 1 })
    }

    fn push(&mut self, iq: &[Complex32], out: &mut Vec<Message>) -> usize {
        let mut read = 0;
        for part in iq.chunks(self.piece.max(1)) {
            let mut x = part.to_vec();
            self.mixer.process(&mut x);
            self.middle.clear();
            self.first.process(&x, &mut self.middle);
            self.soften();
            let mut z = Vec::new();
            self.second.process(&self.middle, &mut z);
            for t in &mut self.tones {
                t.push(&z);
            }
            read += self.follow(out);
            let now = self.now();
            let doubt = self.lock.as_ref().is_none_or(|l| l.unclear > 0.35);
            if doubt && (now - self.looked) as f64 >= LOOK_S * self.rate {
                self.looked = now;
                if let Some(p) = self.find() {
                    self.take(p, out);
                    read += self.follow(out);
                }
            }
            let extra = self.tones[0].strength.len().saturating_sub((KEPT_S * self.rate) as usize);
            for t in &mut self.tones {
                t.strength.drain(..extra);
            }
            self.gone += extra as u64;
        }
        read
    }

    /// Crackles are short here and strong. Past the next filter they would be as long as bits, so they are taken down to
    /// the usual power before it.
    fn soften(&mut self) {
        for v in &mut self.middle {
            let p = v.norm_sqr();
            if self.usual == 0.0 {
                self.usual = p;
            }
            if p > CRACKLE * self.usual {
                *v *= (self.usual / p).sqrt();
            }
            self.usual += self.learns * (p.min(CRACKLE * self.usual) - self.usual);
        }
    }

    /// Samples so far.
    fn now(&self) -> u64 {
        self.gone + self.tones[0].strength.len() as u64
    }

    /// The strength of tone `k` over the bit that ends at sample `at` of all.
    fn strength(&self, k: usize, at: f64) -> f32 {
        let i = at - self.gone as f64;
        let s = &self.tones[k].strength;
        if i < 0.0 || i as usize + 1 >= s.len() {
            return 0.0;
        }
        let f = i.fract() as f32;
        s[i as usize] * (1.0 - f) + s[i as usize + 1] * f
    }

    /// How much more of B than of Y there is in a bit, and how much of both.
    fn bit(&self, tone: usize, at: f64) -> (f32, f32) {
        let (y, b) = (self.strength(tone, at), self.strength(tone + STEPS, at));
        (b - y, b + y)
    }

    /// Looks for a station in the last seconds.
    fn find(&self) -> Option<Place> {
        let s = &self.tones[0].strength;
        let span = LOOKED_AT as f64 * self.bit;
        if (s.len() as f64) < span + self.bit + 2.0 {
            return None;
        }
        const PHASES: usize = 8;
        let end = self.now() as f64 - 2.0;
        let mut best: Option<Place> = None;
        for tone in 0..self.tones.len() - STEPS {
            for phase in 0..PHASES {
                let from = end - span - phase as f64 * self.bit / PHASES as f64;
                let raw: Vec<(f32, f32)> = (0..LOOKED_AT).map(|n| self.bit(tone, from + n as f64 * self.bit)).collect();
                let n = LOOKED_AT as f32;
                let level = raw.iter().map(|v| v.1).sum::<f32>() / n;
                let eye = raw.iter().map(|v| v.0.abs()).sum::<f32>() / n;
                let bits: Vec<f32> = raw.iter().map(|v| v.0 / v.1.max(level).max(1e-12)).collect();
                let size = bits.iter().map(|v| v.abs()).sum::<f32>().max(1e-12);
                // one tone alone, or the other one missing: not a station, or not its frequency
                if bits.iter().sum::<f32>().abs() > 0.5 * size {
                    continue;
                }
                for o in 0..PAIR {
                    let fits = phasing_fits(&bits, o, size);
                    let fits = if fits > PHASING_FITS { fits } else { copies_fit(&bits, o) };
                    let score = fits * eye;
                    if fits > COPIES_FIT && best.is_none_or(|b| score > b.score) {
                        best = Some(Place { tone, at: from + o as f64 * self.bit, score });
                    }
                }
            }
        }
        best
    }

    /// Follows the station at `p`, unless it is the one followed already.
    fn take(&mut self, p: Place, out: &mut Vec<Message>) {
        let pair = PAIR as f64 * self.bit;
        if let Some(l) = &self.lock {
            let apart = (p.at - l.at).rem_euclid(pair);
            if apart.min(pair - apart) < 0.4 * self.bit && l.tone.abs_diff(p.tone) < 3 {
                return;
            }
            // another station's, or this one in another place: what it was sending is over
            self.reader.end(out);
        }
        let n = LOOKED_AT;
        let level = (0..n).map(|k| self.bit(p.tone, p.at + k as f64 * self.bit).1).sum::<f32>() / n as f32;
        // half in doubt until its characters are read: noise is found out by those that are kept already
        self.lock = Some(Lock { tone: p.tone, at: p.at, level, unclear: 0.5, well_at: p.at, eyes: [0.0; 3], phasing: 0 });
    }

    /// Reads the characters that have come with both their copies.
    fn follow(&mut self, out: &mut Vec<Message>) -> usize {
        let Some(mut l) = self.lock.take() else { return 0 };
        let mut read = 0;
        while l.at + ((LATER + 7) as f64 + 0.5) * self.bit < self.now() as f64 {
            let at = |k: usize| l.at + k as f64 * self.bit;
            let (mut dx, mut rx) = ([0f32; 7], [0f32; 7]);
            let (mut early, mut late, mut level) = (0f32, 0f32, 0f32);
            let mut eyes = [0f32; 3];
            for j in 0..7 {
                for (copy, t) in [(&mut dx, at(j)), (&mut rx, at(LATER + j))] {
                    let (more, both) = self.bit(l.tone, t);
                    copy[j] = more / both.max(l.level).max(1e-12);
                    level += both.min(3.0 * l.level) / 14.0;
                    early += self.bit(l.tone, t - self.bit / 4.0).0.abs();
                    late += self.bit(l.tone, t + self.bit / 4.0).0.abs();
                    eyes[1] += more.abs();
                    if l.tone > 0 {
                        eyes[0] += self.bit(l.tone - 1, t).0.abs();
                    }
                    if l.tone + STEPS + 1 < self.tones.len() {
                        eyes[2] += self.bit(l.tone + 1, t).0.abs();
                    }
                }
            }
            let (sent, clear) = character(&dx, &rx);
            let silent = matches!(sent, Sent::Char(CR | LF | LETTERS | FIGURES));
            let ends_s = (at(LATER + 6) - 1.0) / self.rate - self.late_s;
            if clear > CLEAR {
                // the clock and the frequency go by characters that are clear
                l.at += (0.05 * (late - early) / (late + early).max(1e-12)) as f64 * self.bit;
                l.level += 0.05 * (level - l.level);
                for (e, v) in l.eyes.iter_mut().zip(eyes) {
                    *e += 0.04 * (v - *e);
                }
                if l.eyes[0] > 1.04 * l.eyes[1] {
                    l.tone -= 1;
                    l.eyes = [0.0; 3];
                } else if l.eyes[2] > 1.04 * l.eyes[1] {
                    l.tone += 1;
                    l.eyes = [0.0; 3];
                }
                l.phasing = if sent == Sent::Phasing { l.phasing + 1 } else { 0 };
                read += matches!(sent, Sent::Char(_)) as usize;
            }
            l.unclear += 0.05 * ((clear <= CLEAR) as u8 as f32 - l.unclear);
            if l.unclear < NOISE {
                l.well_at = l.at;
            }
            // noise has a clear character now and then
            let enough = if silent { GUESS } else { READ };
            self.reader.take((clear > enough && l.unclear < NOISE).then_some(sent), ends_s, out);
            l.at += PAIR as f64 * self.bit;
            if l.at - l.well_at > GONE_S * self.rate || (l.unclear > NOISE && self.reader.idle()) {
                self.reader.end(out);
                return read;
            }
        }
        self.lock = Some(l);
        read
    }
}

/// How well `bits` from `o` on are the phasing signals, 1 when they are.
fn phasing_fits(bits: &[f32], o: usize, size: f32) -> f32 {
    let word = MASKS[REPEAT as usize] as u16 | (MASKS[ALPHA as usize] as u16) << 7;
    let sum: f32 = bits.iter().enumerate().map(|(n, v)| if word >> ((n + PAIR - o) % PAIR) & 1 == 1 { *v } else { -v }).sum();
    sum / size
}

/// How well the second copies agree with the first when a DX character begins at bit `o`, times how well the characters
/// have four B. What repeats itself all the time agrees in the RX places too, where a station sends something else.
fn copies_fit(bits: &[f32], o: usize) -> f32 {
    let (mut same, mut size, mut four, mut whole, mut others) = (0f32, 0f32, 0f32, 0f32, 0f32);
    let mut i = o;
    while i + LATER + 7 <= bits.len() {
        let mut c = [0f32; 7];
        for j in 0..7 {
            let (d, r) = (bits[i + j], bits[i + LATER + j]);
            same += d * r;
            size += (d * r).abs();
            c[j] = d + r;
            if i + 7 + LATER + j < bits.len() {
                others += bits[i + 7 + j] * bits[i + 7 + LATER + j];
            }
        }
        c.sort_by(|a, b| b.total_cmp(a));
        four += c[..4].iter().sum::<f32>() - c[4..].iter().sum::<f32>();
        whole += c.iter().map(|v| v.abs()).sum::<f32>();
        i += PAIR;
    }
    if others > 0.6 * same {
        return 0.0;
    }
    let (same, four) = (same / size.max(1e-12), four / whole.max(1e-12));
    same * (4.0 * (four - 0.75)).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sent {
    /// By its place in `WORDS`.
    Char(u8),
    /// Phasing signal 2 in the DX place, 1 in the RX one.
    Phasing,
}

/// The character that two copies give together, and how clear it is: how far the runner-up is, 3 when all is clean.
fn character(dx: &[f32; 7], rx: &[f32; 7]) -> (Sent, f32) {
    let mut order: [usize; 7] = std::array::from_fn(|j| j);
    let sum: [f32; 7] = std::array::from_fn(|j| dx[j] + rx[j]);
    order.sort_by(|&a, &b| sum[b].total_cmp(&sum[a]));
    let four = order[..4].iter().fold(0u8, |m, j| m | 1 << j);
    let fits: f32 = (0..7).map(|j| sign(four, j) * sum[j]).sum();
    let gap = sum[order[3]] - sum[order[4]];
    let phasing: f32 = (0..7).map(|j| sign(MASKS[REPEAT as usize], j) * dx[j] + sign(MASKS[ALPHA as usize], j) * rx[j]).sum();
    if phasing > fits {
        return (Sent::Phasing, (phasing - fits) / 2.0);
    }
    // the nearest other character has two bits the other way round
    (Sent::Char(BY_MASK[four as usize]), gap.min((fits - phasing) / 2.0))
}

/// From characters to messages.
#[derive(Default)]
struct Reader {
    hz: f64,
    figures: bool,
    /// The last characters but for shifts, 255 for one lost.
    tail: VecDeque<u8>,
    phasing: u32,
    state: State,
    /// Since the last message ended.
    loose: Option<Draft>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// After ZCZC: the characters of the name so far, each with whether it came as a figure, and how many of any kind did.
    Name { draft: Draft, name: Vec<(u8, bool)>, came: usize },
    Body(Draft),
}

#[derive(Clone, Default)]
struct Draft {
    id: Option<String>,
    text: String,
    at_s: f64,
    last_s: f64,
    chars: u32,
    lost: u32,
    /// Lost in a row.
    run: u32,
}

/// Text without a name is a message whose beginning was missed after this many clear characters.
const ENOUGH: u32 = 12;

impl Draft {
    fn begun(at_s: f64) -> Self {
        Self { at_s, last_s: at_s, ..Self::default() }
    }

    fn add(&mut self, c: char, at_s: f64) {
        self.run = 0;
        self.last_s = at_s;
        if c == '\n' {
            // every line ends with a carriage return and a line feed, some with several
            while self.text.ends_with(' ') {
                self.text.pop();
            }
            if self.text.is_empty() || self.text.ends_with("\n\n") {
                return;
            }
        } else {
            self.chars += 1;
        }
        self.text.push(c);
    }

    fn miss(&mut self) {
        self.run += 1;
        self.lost += 1;
        self.chars += 1;
        if self.run <= 3 {
            self.text.push('*');
        }
    }

    /// Without its last `n` characters, which were a sign of its end.
    fn cut(&mut self, n: usize) {
        for _ in 0..n {
            match self.text.pop() {
                Some('*') => (self.lost, self.chars) = (self.lost.saturating_sub(1), self.chars.saturating_sub(1)),
                Some(c) if c != '\n' => self.chars = self.chars.saturating_sub(1),
                _ => {}
            }
        }
    }

    fn message(&self, hz: f64, open: bool, whole: bool) -> Message {
        // what was lost after the last clear character is noise after the station
        let text = self.text.trim_end_matches(['*', ' ', '\n']);
        let (lost, chars) = (self.lost.saturating_sub(self.run), self.chars.saturating_sub(self.run));
        Message { hz, id: self.id.clone(), text: text.to_string(), at_s: self.at_s, last_s: self.last_s, chars, lost, open, whole }
    }
}

impl Reader {
    fn idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    /// The last four are `word`, one of them lost at most.
    fn says(&self, word: [u8; 4]) -> bool {
        self.tail.len() == 4 && self.tail.iter().zip(word).all(|(a, b)| *a == b || *a == 255) && self.tail.iter().filter(|a| **a == 255).count() < 2
    }

    fn take(&mut self, c: Option<Sent>, at_s: f64, out: &mut Vec<Message>) {
        const Z: u8 = 25;
        const C: u8 = 2;
        const N: u8 = 13;
        let c = match c {
            Some(Sent::Phasing) => {
                self.phasing += 1;
                self.tail.clear();
                // a station between messages; once may be a mistake
                if self.phasing > 1 {
                    self.end(out);
                    self.figures = false;
                }
                return;
            }
            Some(Sent::Char(c)) => Some(c),
            None => None,
        };
        self.phasing = 0;
        if c == Some(LETTERS) || c == Some(FIGURES) {
            self.figures = c == Some(FIGURES);
            return;
        }
        self.tail.push_back(c.unwrap_or(255));
        if self.tail.len() > 4 {
            self.tail.pop_front();
        }
        if self.says([Z, C, Z, C]) {
            if let State::Body(d) = &mut self.state {
                d.cut(3);
            }
            self.end(out);
            self.figures = false;
            self.state = State::Name { draft: Draft::begun(at_s), name: Vec::new(), came: 0 };
            return;
        }
        if self.says([N, N, N, N]) {
            if let State::Body(mut d) = std::mem::take(&mut self.state) {
                d.cut(3);
                close(&d, self.hz, d.id.is_some(), out);
            }
            self.loose = None;
            self.tail.clear();
            return;
        }
        match &mut self.state {
            State::Idle => {
                // the beginning was missed: loose characters are a message once there are enough of them
                let d = self.loose.get_or_insert_with(|| Draft::begun(at_s));
                put(d, c, self.figures, at_s);
                if d.run > 6 {
                    self.loose = None;
                } else if d.chars - d.lost >= ENOUGH {
                    self.state = State::Body(self.loose.take().unwrap_or_default());
                }
            }
            State::Name { draft, name, came } => {
                *came += 1;
                let ends = matches!(c, Some(CR | LF)) && !name.is_empty();
                match c {
                    Some(c) if c < 26 => name.push((c, self.figures)),
                    _ => {}
                }
                if name.len() == 4 || ends || *came > 8 {
                    draft.id = name_of(name);
                    // more than a name's worth without one: it is text already, or a name that can't be trusted
                    self.state = State::Body(std::mem::take(draft));
                }
            }
            State::Body(d) => put(d, c, self.figures, at_s),
        }
        self.show(out);
    }

    /// The message being sent, as it grows.
    fn show(&self, out: &mut Vec<Message>) {
        if let State::Body(d) = &self.state {
            let m = d.message(self.hz, true, false);
            match out.iter_mut().rev().find(|x| x.open && x.hz == self.hz) {
                Some(x) => *x = m,
                None => out.push(m),
            }
        }
    }

    /// The station went on to something else, or is gone.
    fn end(&mut self, out: &mut Vec<Message>) {
        if let State::Body(d) = std::mem::take(&mut self.state) {
            close(&d, self.hz, false, out);
        }
        self.loose = None;
        self.tail.clear();
    }
}

fn close(d: &Draft, hz: f64, whole: bool, out: &mut Vec<Message>) {
    let m = d.message(hz, false, whole);
    let keep = !m.text.is_empty();
    match out.iter().rposition(|x| x.open && x.hz == hz) {
        Some(i) if keep => out[i] = m,
        Some(i) => {
            out.remove(i);
        }
        None if keep => out.push(m),
        None => {}
    }
}

fn put(d: &mut Draft, c: Option<u8>, figures: bool, at_s: f64) {
    match c {
        None => d.miss(),
        Some(LF) => d.add('\n', at_s),
        Some(SPACE) => d.add(' ', at_s),
        Some(c) if c < 26 => {
            let c = if figures { FIGURE_CASE[c as usize] } else { b'A' + c };
            if c != b' ' {
                d.add(c as char, at_s);
            }
        }
        // a carriage return comes with its line feed; the rest prints nothing
        Some(_) => d.run = 0,
    }
}

/// Two letters and two figures. A name with a character lost would take one from the text instead, so the letters have to
/// have come as letters.
fn name_of(name: &[(u8, bool)]) -> Option<String> {
    let [(station, false), (subject, false), (tens, _), (ones, _)] = name else { return None };
    let digit = |c: &u8| Some(FIGURE_CASE[*c as usize]).filter(u8::is_ascii_digit);
    Some([b'A' + station, b'A' + subject, digit(tens)?, digit(ones)?].iter().map(|&b| b as char).collect())
}

// ---------- synthesis (tests and the demo) ----------

/// The characters of `text`, with the shifts it needs and the spare ones that stations put after every line.
fn encode(text: &str) -> Vec<u8> {
    let (mut out, mut figures) = (vec![LETTERS], false);
    for c in text.chars() {
        let upper = c.to_ascii_uppercase() as u8;
        let (code, figure) = match upper {
            b'\n' => {
                out.extend([CR, LF, LETTERS]);
                figures = false;
                continue;
            }
            b' ' => (SPACE, figures),
            b'A'..=b'Z' => (upper - b'A', false),
            _ => match FIGURE_CASE.iter().position(|&f| f == upper) {
                Some(k) => (k as u8, true),
                None => continue,
            },
        };
        if figure != figures {
            out.push(if figure { FIGURES } else { LETTERS });
            figures = figure;
        }
        out.push(code);
    }
    out
}

/// What a station sends: messages by their names and texts, with `phasing` pairs of phasing signals before each.
pub fn transmission(messages: &[(&str, &str)], phasing: usize) -> Vec<u8> {
    let mut dx = Vec::new();
    for (name, text) in messages {
        dx.extend(std::iter::repeat_n(REPEAT, phasing));
        dx.extend(encode(&format!("ZCZC {name}\n{text}\nNNNN\n\n")));
    }
    bits_of(&dx)
}

/// The bits of characters in the DX places, each again in an RX place, and the sign of the end.
fn bits_of(dx: &[u8]) -> Vec<u8> {
    let mut bits = Vec::new();
    for i in 0..dx.len() + 3 {
        let first = dx.get(i).copied().unwrap_or(ALPHA);
        let second = match i.checked_sub(2).and_then(|i| dx.get(i)) {
            Some(&c) if c != REPEAT => c,
            _ => ALPHA,
        };
        for c in [first, second] {
            bits.extend((0..7).map(|j| MASKS[c as usize] >> j & 1));
        }
    }
    bits
}

/// A station on the air.
pub struct Station {
    pub hz: f64,
    /// When it begins, s.
    pub at_s: f64,
    pub bits: Vec<u8>,
    pub power: f32,
}

/// What is between the stations and the samples.
#[derive(Clone, Copy, Debug, Default)]
pub struct Path {
    /// As `voice::Air::noise`.
    pub noise: f32,
    /// How far off the receiver is tuned.
    pub off_hz: f64,
    /// How much faster than the receiver's the stations' clocks are.
    pub drift_ppm: f64,
    /// Seconds from one fade to nothing to the next, 0 for none.
    pub fades_s: f64,
    /// Crackles a second, each a few milliseconds of noise a hundred times as strong.
    pub crackles: f64,
}

/// Where the demo's receiver is tuned.
pub const DEMO_HZ: f64 = 504e3;

/// What the demo hears in the `seconds` from `start_s` on: a warning and a forecast on 518 kHz in turns, and one on 490.
/// The stations and the places are made up. In pieces of whole seconds a bit is never cut.
pub fn demo(start_s: f64, seconds: f64, fs: f64) -> Vec<Complex32> {
    let warning = "291130 UTC DEC\nDEMO COAST RADIO\nNAV WARN 42/26\nLIGHT BUOY 'NORTH 3' 41-12.5N 031-07.8W UNLIT.";
    let forecast = "DEMO COAST RADIO\nFORECAST FOR 24 HOURS:\nAREA 4: SW 5, VISIBILITY GOOD.\nAREA 5: W 7 TO GALE 8, RAIN.";
    let harbour = "DEMO HARBOUR\nDREDGING IN THE NORTH CHANNEL.\nPASS AT LOW SPEED.";
    let turns = [(518e3, transmission(&[("FA12", warning), ("FE34", forecast)], 28)), (490e3, transmission(&[("LA07", harbour)], 40))];
    let stations: Vec<Station> = turns
        .into_iter()
        .map(|(hz, bits)| {
            let every = (bits.len() as f64 / BAUD).ceil() + 2.0;
            Station { hz, at_s: (start_s / every).floor() * every, bits, power: 0.15 }
        })
        .collect();
    synth(&stations, start_s, seconds, fs, DEMO_HZ, Path { noise: 0.1, off_hz: 6.0, ..Path::default() }, start_s as u64)
}

/// The stations as a receiver at `fs` hears them around `center_hz`, for `seconds` from `start_s` on.
pub fn synth(stations: &[Station], start_s: f64, seconds: f64, fs: f64, center_hz: f64, path: Path, seed: u64) -> Vec<Complex32> {
    let mut g = crate::voice::Lcg(seed);
    let n = (seconds * fs) as usize;
    let crackle = (0.004 * fs) as usize;
    let mut loud = 0usize;
    let mut out: Vec<Complex32> = (0..n)
        .map(|_| {
            if path.crackles > 0.0 && ((g.next() + 0.5) as f64) < path.crackles / fs {
                loud = crackle;
            }
            loud = loud.saturating_sub(1);
            let a = if loud > 0 { 100.0 * path.noise } else { path.noise };
            Complex32::new(a * g.next(), a * g.next())
        })
        .collect();
    for s in stations {
        let mut phase = 0f64;
        for (i, o) in out.iter_mut().enumerate() {
            let t = start_s + i as f64 / fs;
            let bit = (t - s.at_s) * BAUD * (1.0 + path.drift_ppm * 1e-6);
            if bit < 0.0 || bit as usize >= s.bits.len() {
                continue;
            }
            let tone = if s.bits[bit as usize] == 1 { SHIFT_HZ } else { -SHIFT_HZ };
            phase = (phase + TAU * (s.hz - center_hz + path.off_hz + tone) / fs) % TAU;
            let fade = if path.fades_s > 0.0 { (TAU / 2.0 * t / path.fades_s).sin().abs() as f32 } else { 1.0 };
            *o += Complex32::from_polar(s.power * fade, phase as f32);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 48e3;
    const MID: f64 = 510e3;
    const WARNING: &str = "291130 UTC DEC\nDEMO COAST RADIO\nNAV WARN 42/26\nLIGHT BUOY 'NORTH 3' 41-12.5N 031-07.8W\nUNLIT AND 0.5 NM OFF STATION.\nALL SHIPS KEEP CLEAR";
    const FORECAST: &str = "GALE WARNING AREAS 4 AND 5: W 8, SEA 4-5 M (ROUGH)";

    fn station(hz: f64, messages: &[(&str, &str)], phasing: usize) -> Station {
        Station { hz, at_s: 1.0, bits: transmission(messages, phasing), power: 0.2 }
    }

    /// Everything that a stream of `seconds` gives, a tenth of a second at a time.
    fn heard(stations: &[Station], seconds: f64, path: Path, seed: u64) -> Summary {
        let iq = synth(stations, 0.0, seconds, FS, MID, path, seed);
        let mut l = Listener::new(FS, MID);
        for c in iq.chunks(4800) {
            l.push(c);
        }
        l.summary
    }

    /// The noise for a strength of the bits against it, Eb/N0 in dB, of a station of 0.2.
    fn noise_at(eb_n0_db: f64) -> f32 {
        // a uniform one of ±0.5 a: a²/12 in each of the two parts
        let n0 = 0.2f64 * 0.2 / BAUD / 10f64.powf(eb_n0_db / 10.0);
        (n0 * FS * 6.0).sqrt() as f32
    }

    #[test]
    fn every_word_has_four_b_and_a_character_of_its_own() {
        assert!(MASKS.iter().all(|m| m.count_ones() == 4));
        let mut all = MASKS.to_vec();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 35);
        assert_eq!(FIGURE_CASE.len(), 26);
    }

    #[test]
    fn two_messages_one_after_another() {
        let s = [station(518e3, &[("FA12", WARNING), ("FE34", FORECAST)], 40)];
        let path = Path { noise: 0.05, off_hz: 23.0, drift_ppm: 60.0, ..Path::default() };
        let got = heard(&s, 60.0, path, 3).messages;
        assert_eq!(got.len(), 2, "{got:?}");
        for (m, (id, text)) in got.iter().zip([("FA12", WARNING), ("FE34", FORECAST)]) {
            assert_eq!((m.id.as_deref(), m.text.as_str()), (Some(id), text));
            assert!(m.whole && !m.open && m.lost == 0 && m.hz == 518e3, "{m:?}");
        }
        assert!((got[0].at_s - (1.0 + 45.0 * 0.14 + 0.35)).abs() < 0.3, "{}", got[0].at_s);
    }

    #[test]
    fn tuned_in_the_middle_of_a_message() {
        let s = [Station { at_s: -12.0, ..station(518e3, &[("FA12", WARNING)], 40) }];
        let got = heard(&s, 30.0, Path { noise: 0.05, ..Path::default() }, 5).messages;
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].id.is_none() && !got[0].whole && WARNING.ends_with(&got[0].text) && got[0].text.len() > 80, "{:?}", got[0]);
    }

    #[test]
    #[ignore]
    fn how_it_does() {
        for (name, fades_s, crackles) in [("steady", 0.0, 0.0), ("fades", 7.0, 0.0), ("crackles", 0.0, 3.0)] {
            for db in [4.0, 6.0, 7.0, 8.0, 9.0, 10.0, 12.0, 15.0] {
                let (mut found, mut lost, mut wrong, mut chars) = (0, 0, 0, 0);
                for seed in 0..6 {
                    let s = [Station { at_s: 1.0 + 0.9 * seed as f64, ..station(518e3, &[("FA12", WARNING)], 40) }];
                    let path = Path { noise: noise_at(db), off_hz: 15.0, drift_ppm: 40.0, fades_s, crackles };
                    let got = heard(&s, 45.0, path, 100 + seed).messages;
                    let Some(m) = got.iter().find(|m| m.id.as_deref() == Some("FA12")) else {
                        continue;
                    };
                    found += 1;
                    chars += m.chars;
                    lost += m.lost;
                    if m.text.len() == WARNING.len() {
                        wrong += m.text.bytes().zip(WARNING.bytes()).filter(|(a, b)| a != b && *a != b'*').count();
                    } else {
                        if seed < 2 { println!("  {:?}", m.text) }
                    }
                }
                println!("{name} {db} dB: {found} of 6, {:.1} % lost, {:.2} % wrong", 100.0 * lost as f64 / chars.max(1) as f64, 100.0 * wrong as f64 / chars.max(1) as f64);
            }
        }
    }

    #[test]
    #[ignore]
    fn how_clear_is_clear() {
        let mut g = crate::voice::Lcg(9);
        for db in [5.0, 7.0, 9.0] {
            // the two tones of a bit as their strengths come out of the correlators
            let a = 10f32.powf(db / 20.0) * 2f32.sqrt();
            let mut gauss = || (0..12).map(|_| g.next()).sum::<f32>();
            let mut bins = [[0u32; 2]; 12];
            let level = (a * a + 1.0).sqrt() + 1.25;
            for n in 0..200_000usize {
                let c = n % 35;
                let mut copy = || -> [f32; 7] {
                    std::array::from_fn(|j| {
                        let with = (a + gauss()).hypot(gauss());
                        let without = gauss().hypot(gauss());
                        sign(MASKS[c], j) * (with - without) / (with + without).max(level)
                    })
                };
                let (sent, clear) = character(&copy(), &copy());
                bins[((clear * 5.0) as usize).min(11)][(sent == Sent::Char(c as u8)) as usize] += 1;
            }
            println!("{db} dB");
            for (k, [bad, good]) in bins.iter().enumerate() {
                println!("  {:.1}: {:5.2} % of all, {:5.2} % right", k as f64 / 5.0, (bad + good) as f64 / 2000.0, 100.0 * *good as f64 / (bad + good).max(1) as f64);
            }
        }
    }

    /// What isn't NAVTEX gives nothing, however strong: noise, a carrier, another teleprinter at 50 and at 100 bit/s.
    #[test]
    fn nothing_from_anything_else() {
        let mut g = crate::voice::Lcg(77);
        let random: Vec<u8> = (0..9000).map(|_| g.bit()).collect();
        let slow: Vec<u8> = random.iter().flat_map(|&b| [b, b]).take(9000).collect();
        for (what, bits) in [("noise", vec![]), ("carrier", vec![1; 9000]), ("on and off", (0..9000).map(|i| (i / 3 % 2) as u8).collect()), ("fast", random), ("slow", slow)] {
            for seed in 0..3 {
                let s = [Station { hz: 518e3, at_s: 0.0, bits: bits.clone(), power: 0.2 }];
                let got = heard(&s, 90.0, Path { noise: 0.3, ..Path::default() }, seed);
                assert!(got.messages.is_empty() && got.on_air.is_empty(), "{what}: {got:?}");
            }
        }
    }

    /// Both channels in one wide stream, with a broadcaster of medium waves forty times as strong next to them.
    #[test]
    fn both_channels_beside_a_broadcaster() {
        let fs = 300e3;
        let stations = [
            Station { hz: 518e3, at_s: 0.0, bits: transmission(&[("FA12", WARNING)], 30), power: 0.01 },
            Station { hz: 490e3, at_s: 0.5, bits: transmission(&[("LE07", FORECAST)], 30), power: 0.01 },
        ];
        let mut iq = synth(&stations, 0.0, 32.0, fs, 504e3, Path { noise: 0.05, off_hz: -14.0, ..Path::default() }, 8);
        for (i, v) in iq.iter_mut().enumerate() {
            let t = i as f64 / fs;
            *v += Complex32::from_polar(0.4 * (1.0 + 0.6 * (TAU * 700.0 * t).sin() as f32), (TAU * (45e3 * t).fract()) as f32);
        }
        let mut l = Listener::new(fs, 504e3);
        for c in iq.chunks(75_000) {
            l.push(c);
        }
        let mut got: Vec<_> = l.summary.messages.iter().map(|m| (m.hz, m.id.as_deref(), m.text.as_str(), m.whole)).collect();
        got.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(got, [(490e3, Some("LE07"), FORECAST, true), (518e3, Some("FA12"), WARNING, true)]);
    }

    /// On short waves the radio's clock counts for more, and two channels are 500 Hz apart.
    #[test]
    fn short_waves_far_off() {
        let s = [
            Station { hz: 4209.5e3, at_s: 0.5, bits: transmission(&[("KA79", WARNING)], 30), power: 0.2 },
            Station { hz: 4210e3, at_s: 0.0, bits: transmission(&[("WB01", FORECAST)], 30), power: 0.1 },
        ];
        let iq = synth(&s, 0.0, 32.0, FS, 4205e3, Path { noise: 0.1, off_hz: 95.0, drift_ppm: 22.0, ..Path::default() }, 8);
        let mut l = Listener::new(FS, 4205e3);
        let mut off = Vec::new();
        for c in iq.chunks(12_000) {
            l.push(c);
            off.extend(l.summary.on_air.iter().map(|s| s.off_hz));
        }
        let got: Vec<_> = l.summary.messages.iter().map(|m| (m.hz, m.id.as_deref(), m.whole)).collect();
        assert_eq!(got, [(4210e3, Some("WB01"), true), (4209.5e3, Some("KA79"), true)], "{:?}", l.summary);
        assert!(off.iter().all(|o| (o - 95.0).abs() < 18.0), "{off:?}");
    }

    fn read(sent: &[Option<Sent>]) -> Vec<Message> {
        let (mut r, mut out) = (Reader { hz: 518e3, ..Reader::default() }, Vec::new());
        for (i, c) in sent.iter().enumerate() {
            r.take(*c, i as f64 * 0.14, &mut out);
        }
        out
    }

    fn sent(text: &str) -> Vec<Option<Sent>> {
        encode(text).into_iter().map(|c| Some(Sent::Char(c))).collect()
    }

    #[test]
    fn a_name_that_is_not_clear_is_no_name() {
        let text = "ZCZC FA12\nLIGHT UNLIT\nNNNN\n";
        let whole = sent(text);
        assert_eq!(read(&whole)[0].id.as_deref(), Some("FA12"));
        // F, A, 1 and 2, after a shift, ZCZC and a space, with one more shift before the figures
        for k in [6, 7, 9, 10] {
            let mut c = whole.clone();
            c[k] = None;
            let got = read(&c);
            assert_eq!(got.len(), 1);
            assert!(got[0].id.is_none() && !got[0].whole && got[0].text.ends_with("LIGHT UNLIT"), "{k}: {:?}", got[0]);
        }
        // the space, or the shift, says nothing by itself
        for k in [5, 8] {
            let mut c = whole.clone();
            c[k] = None;
            assert_eq!(read(&c)[0].id.as_deref(), Some("FA12"), "{k}");
        }
    }

    #[test]
    fn a_message_without_its_end() {
        // the next one begins, or the station is between messages
        let mut c = sent("ZCZC FA12\nLIGHT UNLIT\n");
        c.extend(sent("ZCZC FB03\nGALE"));
        let got = read(&c);
        assert_eq!((got.len(), got[0].text.as_str(), got[0].open, got[0].whole), (2, "LIGHT UNLIT", false, false));
        assert!(got[1].open);
        c.extend([Some(Sent::Phasing); 3]);
        assert!(!read(&c)[1].open);
        // one N of the end lost
        let mut c = sent("ZCZC FA12\nLIGHT UNLIT\nNNNN");
        let n = c.len() - 2;
        c[n] = None;
        assert_eq!((read(&c)[0].text.as_str(), read(&c)[0].whole, read(&c)[0].lost), ("LIGHT UNLIT", true, 0));
    }
}
