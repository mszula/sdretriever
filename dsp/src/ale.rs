//! ALE in the sound of what is being listened to: how stations of short waves find each other without an operator (automatic
//! link establishment, the second generation, MIL-STD-188-141, appendix A). A station calls another one by its address on
//! one channel after another until it answers, and now and then says its own address, so that the others know where it is
//! heard. Coast guards, armies, aid organisations and radio amateurs use it.
//!
//! Eight tones 250 Hz apart from 750 Hz up, 125 a second, each for three bits. A word has a kind and three
//! characters, 24 bits, that a Golay code makes 48; with one more bit it is sent three times, which takes 49 tones.
//! That code alone finds something in every third word of noise, so a word counts when most of the tones that it
//! would be sent with are there, and a transmission when it has two of them in step that belong to addresses. Who
//! calls whom is written down. A message is written down only when it goes to everybody.

use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::LazyLock;

use rustfft::num_complex::Complex32;

use crate::filter::{RealDecimator, lowpass};
use crate::written::{Pages, Text};

/// Tones a second, and how many times the sound is looked at in one.
const BAUD: f64 = 125.0;
const TIMES: usize = 4;
/// The sound is brought down to about this, its own rate over a whole number.
const RATE: f64 = 8_000.0;
/// The strength of a tone is taken every so many Hz: at the lowest one, the next one and so on, and at so many places on
/// both sides, as the station may be off.
const PLACE_HZ: f64 = 31.25;
const LOWEST: usize = 24;
const NEXT: usize = 8;
const OFF: usize = 4;
const PLACES: usize = 2 * OFF + 1;
/// The three bits of each tone from the lowest one up.
const BITS: [u8; 8] = [0b000, 0b001, 0b011, 0b010, 0b110, 0b111, 0b101, 0b100];
/// Bits in a copy of a word; as many tones carry all three. Looks in that time.
const WORD: usize = 49;
const STEP: u64 = (WORD * TIMES) as u64;

/// How alike the three copies have to be to read them, 1 when they are the same (one in a hundred is that in noise), and
/// how many of the 49 tones have to be those that the word would be sent with: for a word anywhere, and for one where the
/// next is expected. In noise 14 are, and up to 25 in fourteen thousand words.
const ALIKE: f32 = 0.72;
const SURE: u32 = 29;
const EXPECTED: u32 = 26;
/// As many of the same tone are no word, which has at most 27, but something that stands still.
const SAME: usize = 32;
/// The strongest tone has 3.6 times the power of the others on average in noise, and this much in one word of a hundred.
/// With more there is something, even if it can't be read.
const STILL: f32 = 4.2;
/// Looks after which a better word nearby would have come, and so far from its place the next one may be.
const NEAR: u64 = 3;
const LATE: u64 = 2;
/// After so many words that can't be read a transmission is over.
const GONE: usize = 3;
/// A station listens to many channels in turn, so the next call may be a while off, s.
const PAUSE_S: f64 = 900.0;
/// Two stations tuned this close are on one channel, Hz.
const APART_HZ: f64 = 100.0;

/// The rows of the Golay code's parity matrix (figure A-6), for each data bit from the first.
const PARITY: [u16; 12] = [
    0b101011100011, 0b111110010010, 0b110100101011, 0b110001110110, 0b110011011001, 0b011001101101,
    0b001100110111, 0b101101111000, 0b010110111100, 0b001011011110, 0b101110001101, 0b010111000111,
];
/// Twelve bits and their check bits, for each value of the first.
static CODES: LazyLock<Vec<u32>> = LazyLock::new(|| (0..4096).map(golay).collect());

fn golay(data: u32) -> u32 {
    let check = PARITY.iter().enumerate().filter(|(i, _)| data >> (11 - i) & 1 == 1).fold(0, |a, (_, p)| a ^ p);
    data << 12 | check as u32
}

const THRU: u8 = 0b001;
const TO: u8 = 0b010;
const TWAS: u8 = 0b011;
const FROM: u8 = 0b100;
const TIS: u8 = 0b101;
const CMD: u8 = 0b110;
const DATA: u8 = 0b000;
const REP: u8 = 0b111;

/// A word: its kind and three characters.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Word {
    kind: u8,
    text: [u8; 3],
}

impl Word {
    fn of(bits: u32) -> Word {
        Word { kind: (bits >> 21) as u8, text: [14, 7, 0].map(|k| (bits >> k & 0x7f) as u8) }
    }

    fn bits(&self) -> u32 {
        self.text.iter().fold(self.kind as u32, |a, &c| a << 7 | c as u32)
    }

    /// Addresses have letters, digits, @ and ?.
    fn has_signs_of_addresses(&self) -> bool {
        self.text.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || b"@?".contains(c))
    }

    /// Letters and digits, filled up with @ at the end, and ? for any of them.
    fn in_address(&self) -> bool {
        self.has_signs_of_addresses() && self.text.iter().skip_while(|&&c| c != b'@').all(|&c| c == b'@')
    }

    /// The beginning of an address. Some that stand for many stations have an @ in front, or a ? on both sides of one.
    fn begins_address(&self) -> bool {
        let usual = self.in_address() && self.text[0] != b'@';
        match self.kind {
            TO => usual || self.has_signs_of_addresses() && self.text.contains(&b'@'),
            THRU | FROM | TIS | TWAS => usual,
            _ => false,
        }
    }
}

/// The 49 bits of a copy of a word, the first one the highest: the bits of both halves take turns, and the check bits of the
/// second one are upside down.
fn copy(word: &Word) -> u64 {
    let (a, b) = (CODES[(word.bits() >> 12) as usize], CODES[(word.bits() & 0xfff) as usize] ^ 0xfff);
    (0..24).rev().fold(0, |x, k| x << 2 | ((a >> k & 1) << 1 | b >> k & 1) as u64) << 1
}

/// The three bits of each of the 49 tones of a word.
fn tones(word: &Word) -> [u8; WORD] {
    let bits = copy(word);
    let bit = |k: usize| (bits >> (WORD - 1 - k % WORD) & 1) as u8;
    std::array::from_fn(|i| bit(3 * i) << 2 | bit(3 * i + 1) << 1 | bit(3 * i + 2))
}

/// How much more each bit of a tone looks like 1 than 0, from -1 to 1, the bits of the strongest tone, its power, and the
/// others' on average.
type Tone = ([f32; 3], u8, f32, f32);
/// That for each place.
type Look = [Tone; PLACES];

struct Transmission {
    /// The look at which its latest word ended, and its place.
    at: u64,
    place: usize,
    /// How many tones of that word were there, 0 when it couldn't be read.
    there: u32,
    words: Vec<Option<Word>>,
    /// Times since the latest one when there was nothing.
    silent: usize,
}

impl Transmission {
    /// What is after silence and can't be read may be something else.
    fn add(&mut self, word: Option<Word>) {
        if word.is_none() && self.silent > 0 {
            self.silent += 1;
            return;
        }
        self.words.extend(std::iter::repeat_n(None, std::mem::take(&mut self.silent)));
        self.words.push(word);
    }

    fn is_over(&self) -> bool {
        self.silent + self.words.iter().rev().take_while(|w| w.is_none()).count() >= GONE
    }
}

pub struct Decoder {
    low: RealDecimator,
    rate: f64,
    /// The latest sound, and where in it the next look begins.
    sound: Vec<f32>,
    from: f64,
    /// A wave as long as a tone for each frequency that is looked at, from the lowest up.
    waves: Vec<Vec<Complex32>>,
    /// The latest looks, and how many there were.
    looks: VecDeque<Look>,
    now: u64,
    /// The best word lately: the look at which it ended, its place, how many of its tones are there, and how strong they are.
    best: Option<(u64, usize, Word, (u32, f32))>,
    coming: Option<Transmission>,
    pages: Pages,
}

impl Decoder {
    pub fn new(fs: f64) -> Decoder {
        let step = ((fs / RATE).round() as usize).max(1);
        let rate = fs / step as f64;
        let mut pages = Pages::new("ale", BAUD * TIMES as f64, APART_HZ);
        pages.over_s = PAUSE_S;
        let wave = |place: usize| {
            let turn = -TAU * place as f64 * PLACE_HZ / rate;
            (0..(rate / BAUD).round() as usize).map(|i| Complex32::from_polar(1.0, (turn * i as f64) as f32)).collect()
        };
        Decoder {
            low: RealDecimator::new(lowpass(12 * step + 1, 3_200.0, fs), step), rate, sound: Vec::new(), from: 0.0,
            waves: (LOWEST - OFF..=LOWEST + 7 * NEXT + OFF).map(wave).collect(),
            looks: VecDeque::new(), now: 0, best: None, coming: None, pages,
        }
    }

    pub fn push(&mut self, sound: &[f32]) {
        self.low.process(sound, &mut self.sound);
        while self.look() {
            self.listen();
        }
        let gone = (self.from as usize).min(self.sound.len());
        self.sound.drain(..gone);
        self.from -= gone as f64;
        self.pages.tidy(self.now);
    }

    /// Takes the tones in the next part of the sound; false when it isn't there yet.
    fn look(&mut self) -> bool {
        let from = self.from.round() as usize;
        let Some(sound) = self.sound.get(from..from + self.waves[0].len()) else { return false };
        self.from += self.rate / BAUD / TIMES as f64;
        let there: Vec<f32> = self.waves.iter().map(|w| w.iter().zip(sound).map(|(w, &v)| w * v).sum::<Complex32>().norm()).collect();
        let look = std::array::from_fn(|place| {
            let tones: [f32; 8] = std::array::from_fn(|k| there[place + k * NEXT]);
            let bits = std::array::from_fn(|b| {
                let most = |one: u8| tones.iter().zip(BITS).filter(|(_, t)| t >> (2 - b) & 1 == one).fold(0f32, |a, (v, _)| a.max(*v));
                let (one, zero) = (most(1), most(0));
                (one - zero) / (one + zero).max(1e-12)
            });
            let strongest = (0..8).max_by(|&a, &b| tones[a].total_cmp(&tones[b])).unwrap();
            let (power, all) = (tones[strongest] * tones[strongest], tones.iter().map(|t| t * t).sum::<f32>());
            (bits, BITS[strongest], power, (all - power) / 7.0)
        });
        self.looks.push_back(look);
        self.now += 1;
        if self.looks.len() > STEP as usize + 2 * (NEAR + LATE) as usize {
            self.looks.pop_front();
        }
        true
    }

    /// The three copies of a word that would end with look `at` on top of each other, and how alike they are.
    fn copies(&self, at: u64, place: usize) -> Option<([f32; WORD], f32)> {
        let (mut sum, mut all) = ([0f32; WORD], 1e-9);
        for (i, (bits, ..)) in self.heard(at, place)?.enumerate() {
            for (b, v) in bits.iter().enumerate() {
                sum[(3 * i + b) % WORD] += v;
                all += v.abs();
            }
        }
        let alike = sum.iter().map(|v| v.abs()).sum::<f32>() / all;
        Some((sum, alike))
    }

    /// The tones of a word that would end with look `at`.
    fn heard(&self, at: u64, place: usize) -> Option<impl Iterator<Item = &Tone>> {
        let last = (at + self.looks.len() as u64).checked_sub(self.now + 1)? as usize;
        let first = last.checked_sub((WORD - 1) * TIMES)?;
        Some((first..=last).step_by(TIMES).map(move |i| &self.looks[i][place]))
    }

    /// How strong the strongest tones are, and the others.
    fn power(&self, at: u64, place: usize) -> (f32, f32) {
        self.heard(at, place).map_or((0.0, 0.0), |tones| tones.fold((0.0, 0.0), |a, t| (a.0 + t.2, a.1 + t.3)))
    }

    /// That word, and how many of its tones are there.
    fn word(&self, at: u64, place: usize, least: f32) -> Option<(Word, u32)> {
        let (sum, _) = self.copies(at, place).filter(|c| c.1 > least)?;
        let mut same = [0; 8];
        self.heard(at, place)?.for_each(|t| same[t.1 as usize] += 1);
        if same.iter().any(|&n| n > SAME) {
            return None;
        }
        let half = |second: usize| {
            let bit = |k: usize| if second == 1 && k >= 12 { -sum[2 * k + 1] } else { sum[2 * k + second] };
            // how well each value of eight bits fits its part
            let part: [[f32; 256]; 3] =
                std::array::from_fn(|p| std::array::from_fn(|v| (0..8).map(|k| if v >> (7 - k) & 1 == 1 { bit(8 * p + k) } else { -bit(8 * p + k) }).sum()));
            let mut best = (f32::MIN, 0);
            for &c in CODES.iter() {
                let fits = part[0][(c >> 16) as usize] + part[1][(c >> 8 & 0xff) as usize] + part[2][(c & 0xff) as usize];
                if fits > best.0 {
                    best = (fits, c >> 12);
                }
            }
            best.1
        };
        let word = Word::of(half(0) << 12 | half(1));
        let there = self.heard(at, place)?.zip(tones(&word)).filter(|(heard, t)| heard.1 == *t).count();
        Some((word, there as u32))
    }

    /// Reads the words that end about now.
    fn listen(&mut self) {
        for place in 0..PLACES {
            let Some((word, there)) = self.word(self.now, place, ALIKE) else { continue };
            // what is out of step with a transmission is mostly the same words, read badly
            let sensible = match &self.coming {
                Some(t) if in_step(t, self.now, place) => true,
                Some(t) => there > t.there && word.begins_address(),
                None => word.begins_address(),
            };
            let there = (there, self.power(self.now, place).0);
            if sensible && there.0 >= SURE && self.best.is_none_or(|b| there > b.3) {
                self.best = Some((self.now, place, word, there));
            }
        }
        if let Some((at, place, word, (there, _))) = self.best {
            if self.now - at >= NEAR {
                self.best = None;
                if !self.coming.as_ref().is_some_and(|t| in_step(t, at, place)) {
                    self.write();
                }
                let t = self.coming.get_or_insert_with(|| Transmission { at, place, there, words: Vec::new(), silent: 0 });
                (t.at, t.place, t.there) = (at, place, there);
                t.add(Some(word));
            }
        } else if let Some(t) = self.coming.as_ref().filter(|t| self.now >= t.at + STEP + LATE + NEAR) {
            // the next word is less clear than that, but its place is known
            let expected = t.at + STEP;
            let places = t.place.saturating_sub(1)..=(t.place + 1).min(PLACES - 1);
            let near = (expected - LATE..=expected + LATE).flat_map(|at| places.clone().map(move |place| (at, place)));
            let found = near.filter_map(|(at, place)| self.word(at, place, 0.0).map(|(word, there)| (there, at, place, word))).max_by_key(|f| f.0);
            let found = found.filter(|f| f.0 >= EXPECTED);
            let (strongest, others) = found.map_or(self.power(expected, t.place), |f| self.power(f.1, f.2));
            let found = found.filter(|f| f.0 >= SURE || strongest > STILL * others);
            let t = self.coming.as_mut().unwrap();
            (t.there, t.at) = found.map_or((0, expected), |f| (f.0, f.1));
            match found {
                None if strongest < STILL * others => t.silent += 1,
                _ => t.add(found.map(|f| f.3)),
            }
            if t.is_over() {
                self.write();
            }
        }
    }

    /// The transmission is over: writes down what it said.
    fn write(&mut self) {
        let Some(t) = self.coming.take() else { return };
        let Some(line) = said(&t.words) else { return };
        let page = self.pages.of((t.place as f64 - OFF as f64) * PLACE_HZ, BAUD, t.at);
        page.text.shift_hz = NEXT as f64 * PLACE_HZ;
        if !page.text.text.is_empty() {
            page.text.text.push('\n');
        }
        page.text.text.push_str(&line);
    }

    /// The texts that have ended since the last call.
    pub fn take(&mut self) -> Vec<Text> {
        self.pages.take()
    }

    /// Those that are coming in, as they stand.
    pub fn texts(&self) -> Vec<Text> {
        self.pages.texts(self.now)
    }

    /// The listening is over: so are the texts.
    pub fn end(&mut self) {
        self.write();
        self.pages.end(self.now);
    }
}

/// Whether a word that ends with look `at` is the next one of a transmission.
fn in_step(t: &Transmission, at: u64, place: usize) -> bool {
    at.abs_diff(t.at + STEP) <= LATE && place.abs_diff(t.place) <= 1
}

/// The address of a station as it was heard.
struct Address {
    kind: u8,
    text: String,
    /// It is one word so far, which stations that scan are called with before the whole address comes.
    short: bool,
    /// What came after it was heard and isn't a part of it.
    ended: bool,
}

/// What a transmission says, in the words of the standard. None when too little of it came through.
fn said(words: &[Option<Word>]) -> Option<String> {
    enum Goes {
        Nowhere,
        Address,
        Message,
    }
    let (mut all, mut message) = (Vec::<Address>::new(), None::<String>);
    // what the next words go on with, and the kind of the latest one
    let (mut goes, mut before) = (Goes::Nowhere, DATA);
    // words of addresses: a tone that stands still beside others makes words too, of signs that no address has
    let mut of_addresses = 0;
    for word in words {
        let word = word.filter(|w| match w.kind {
            CMD => true,
            DATA | REP => matches!(goes, Goes::Message) || w.in_address(),
            _ => w.begins_address(),
        });
        let Some(w) = word else {
            if let (Goes::Message, Some(m)) = (&goes, &mut message) {
                m.push('*');
            }
            if !matches!(goes, Goes::Message) {
                goes = Goes::Nowhere;
            }
            before = DATA;
            continue;
        };
        of_addresses += usize::from(w.kind != CMD && !matches!((w.kind, &goes), (DATA | REP, Goes::Message)));
        let text: String = w.text.iter().map(|&c| if (0x20..0x60).contains(&c) { c as char } else { '*' }).collect();
        // right after one that is called there is another one
        let another = w.kind == REP && before == TO;
        if let (Goes::Address, true, Some(a)) = (&goes, another || ![DATA, REP].contains(&w.kind), all.last_mut()) {
            a.ended = !a.short || another || w.kind != a.kind;
        }
        match (w.kind, &goes) {
            (TO | FROM | TIS | TWAS, _) => {
                all.push(Address { kind: w.kind, text, short: true, ended: false });
                goes = Goes::Address;
            }
            (REP, Goes::Address) if another => all.push(Address { kind: TO, text, short: false, ended: false }),
            (DATA | REP, Goes::Address) => {
                let a = all.last_mut()?;
                a.text.push_str(&text);
                a.short = false;
            }
            // a message has letters, other commands haven't
            (CMD, _) if !text.contains('*') => {
                let m = message.get_or_insert_default();
                m.push_str(if m.is_empty() { "" } else { " " });
                m.push_str(&text);
                goes = Goes::Message;
            }
            (DATA | REP, Goes::Message) => message.as_mut()?.push_str(&text),
            _ => goes = Goes::Nowhere,
        }
        before = w.kind;
    }
    // who sends says so at the end, and an address that is filled up has no more words
    if let (Goes::Address, Some(a)) = (goes, all.last_mut()) {
        a.ended |= a.kind != TO;
    }
    all.iter_mut().for_each(|a| a.ended |= a.text.ends_with('@'));
    let to = addresses(all.iter().filter(|a| a.kind == TO));
    let by = addresses(all.iter().filter(|a| [TIS, TWAS].contains(&a.kind))).pop().or_else(|| addresses(all.iter().filter(|a| a.kind == FROM)).pop());
    if of_addresses < 2 || to.is_empty() && by.is_none() {
        return None;
    }
    let mut parts = Vec::new();
    if !to.is_empty() {
        parts.push(format!("TO {}", to.join(", ")));
    }
    if let Some(m) = message {
        // these signs call all stations, or any
        let everybody = to.iter().any(|a| a.starts_with('@') && a.contains('?'));
        parts.push(if everybody { format!("\"{}\"", m.trim_end()) } else { "MESSAGE".to_string() });
    }
    let leaves = all.iter().rev().find(|a| [TIS, TWAS].contains(&a.kind)).is_some_and(|a| a.kind == TWAS);
    parts.push(format!("THIS {} {}", if leaves { "WAS" } else { "IS" }, by.as_deref().unwrap_or("*")));
    Some(parts.join(", "))
}

/// Each address once, without what fills it up, and with a * when there may be more of it.
fn addresses<'a>(heard: impl Iterator<Item = &'a Address>) -> Vec<String> {
    let all: Vec<(&str, bool)> = heard.map(|a| (if a.text.starts_with(['@', '?']) { &a.text[..] } else { a.text.trim_end_matches('@') }, a.ended)).collect();
    let mut out: Vec<String> = Vec::new();
    for &(text, _) in &all {
        // the first word of a longer one, whose rest came another time
        let part = all.iter().any(|a| a.0.len() > text.len() && text.len() % 3 == 0 && a.0.starts_with(text));
        let ended = all.iter().any(|a| a.0 == text && a.1);
        let text = if ended { text.to_string() } else { format!("{text}*") };
        if !part && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

// ---------- synthesis (tests and the demo) ----------

/// Stations that take turns, a pause after each transmission, again and again.
pub struct Sender {
    /// The bits of each tone, None for silence.
    tones: Vec<Option<u8>>,
    /// Tones in a sample, and how many were sent.
    step: f64,
    at: f64,
    fs: f64,
    phase: f64,
}

/// A word at a time, `kind` first, and what goes on with it after.
fn spelled(kind: u8, text: &str) -> Vec<Word> {
    let filler = if kind == CMD { ' ' } else { '@' };
    let mut chars: Vec<u8> = text.bytes().collect();
    chars.resize(text.len().next_multiple_of(3), filler as u8);
    let kinds = std::iter::once(kind).chain([DATA, REP].into_iter().cycle());
    chars.chunks(3).zip(kinds).map(|(c, kind)| Word { kind, text: [c[0], c[1], c[2]] }).collect()
}

/// A transmission from a line: `Q0TEST` says who is there, `Q0TEST>Q1TEST` calls, `Q0TEST>@?@:TEXT` has a message, and
/// `Q0TEST!` wants no answer. So many words come first for stations that scan.
fn transmission(line: &str, scan: usize) -> Vec<Word> {
    let (line, leaves) = line.strip_suffix('!').map_or((line, false), |l| (l, true));
    let (line, message) = line.split_once(':').map_or((line, None), |(l, m)| (l, Some(m)));
    let (by, to) = line.split_once('>').map_or((line, None), |(b, t)| (b, Some(t)));
    let by = spelled(if leaves { TWAS } else { TIS }, by);
    let Some(to) = to else { return by.iter().copied().cycle().take(by.len() * (scan / by.len()).max(2)).collect() };
    let to = spelled(TO, to);
    let mut out = vec![to[0]; scan];
    (0..2).for_each(|_| out.extend(&to));
    out.extend(message.into_iter().flat_map(|m| spelled(CMD, m)));
    out.extend(by);
    out
}

impl Sender {
    pub fn new(lines: &[&str], scan: usize, pause_s: f64, fs: f64) -> Sender {
        let quiet = (pause_s * BAUD) as usize;
        let tones = lines.iter().flat_map(|l| {
            let words = transmission(l, scan);
            words.iter().flat_map(tones).map(Some).chain(std::iter::repeat_n(None, quiet)).collect::<Vec<_>>()
        });
        Sender { tones: tones.collect(), step: BAUD / fs, at: 0.0, fs, phase: 0.0 }
    }

    pub fn seconds(&self) -> f64 {
        self.tones.len() as f64 / BAUD
    }

    /// The angle of the next samples `off_hz` from where a dial would be; None in a pause.
    pub fn next(&mut self, n: usize, off_hz: f64) -> Vec<Option<f64>> {
        let one = |_| {
            let tone = self.tones[self.at as usize % self.tones.len()];
            self.at += self.step;
            let hz = off_hz + 750.0 + 250.0 * BITS.iter().position(|&b| Some(b) == tone).unwrap_or(0) as f64;
            self.phase = (self.phase + TAU * hz / self.fs) % TAU;
            tone.map(|_| self.phase)
        };
        (0..n).map(one).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::Rng;

    /// What the app's receiver gives when the radio runs at 2.28 MS/s: no whole number of samples in a tone.
    const FS: f64 = 23_750.0;

    /// The sound of the stations, each tone with an amplitude of 0.1, in noise that many dB under them in 3 kHz. Fades take
    /// 16 dB, once in so many seconds.
    fn sound(lines: &[&str], scan: usize, seconds: f64, off_hz: f64, snr_db: f64, fades_s: f64, seed: u64) -> Vec<f32> {
        sound_at(FS, lines, scan, seconds, off_hz, snr_db, fades_s, seed)
    }

    #[allow(clippy::too_many_arguments)]
    fn sound_at(fs: f64, lines: &[&str], scan: usize, seconds: f64, off_hz: f64, snr_db: f64, fades_s: f64, seed: u64) -> Vec<f32> {
        let mut g = Rng(seed);
        let mut s = Sender::new(lines, scan, 1.3, fs);
        let noise = (0.005 / 10f64.powf(snr_db / 10.0) * (fs / 2.0) / 3_000.0).sqrt() as f32;
        let sent = s.next((seconds * fs) as usize, off_hz);
        let strength = |i: usize| if fades_s > 0.0 { 0.15 + 0.85 * (TAU / 2.0 * i as f64 / fs / fades_s).sin().abs() as f32 } else { 1.0 };
        sent.iter().enumerate().map(|(i, p)| p.map_or(0.0, |p| 0.1 * strength(i) * p.sin() as f32) + noise * g.gauss()).collect()
    }

    fn read(x: &[f32]) -> Vec<Text> {
        read_at(FS, x)
    }

    fn read_at(fs: f64, x: &[f32]) -> Vec<Text> {
        let mut d = Decoder::new(fs);
        x.chunks(2_400).for_each(|part| d.push(part));
        d.end();
        d.take()
    }

    fn lines(x: &[f32]) -> Vec<String> {
        read(x).iter().flat_map(|t| t.text.lines().map(str::to_string).collect::<Vec<_>>()).collect()
    }

    #[test]
    fn the_code_of_the_standard() {
        // The matrix is what the polynomial gives, x¹¹+x⁹+x⁷+x⁶+x⁵+x+1 and a bit of even parity. The example of figure A-8 has
        // other check bits than the rows that it adds up.
        for data in 0..4096u32 {
            let rest = (11..23).rev().fold(data << 11, |r, i| if r >> i & 1 == 1 { r ^ 0b101011100011 << (i - 11) } else { r });
            let word = data << 11 | rest;
            assert_eq!(golay(data), word << 1 | word.count_ones() & 1);
        }
        assert_eq!((1..4096).map(|d| golay(d).count_ones()).min(), Some(8));
    }

    #[test]
    fn a_word_is_laid_out_as_the_standard_says() {
        let w = Word { kind: TO, text: *b"MIA" };
        assert_eq!((w.bits(), Word::of(w.bits())), (0b010_1001101_1001001_1000001, w));
        // a tone is three bits: the first of both halves, then the second of the first one
        let bits: Vec<u8> = tones(&w).iter().flat_map(|&t| [2, 1, 0].map(|k| t >> k & 1)).collect();
        assert_eq!((bits[0], bits[2], bits[4]), (0, 1, 0), "the kind");
        assert_eq!(bits[1], (w.bits() >> 11 & 1) as u8);
        assert_eq!((bits[48], &bits[..49], &bits[49..98]), (0, &bits[98..], &bits[98..]));
    }

    /// Radios and recordings have many rates, and few of them end in a round one here.
    #[test]
    fn at_any_rate() {
        let sent = ["Q0TEST!", "Q1TEST>Q2TEST"];
        for fs in [23_437.5, 2e6 / 84.0, 24_000.0, 25_000.0, 25_600.0, 48_000.0] {
            let got = read_at(fs, &sound_at(fs, &sent, 6, Sender::new(&sent, 6, 1.3, fs).seconds(), -100.0, -7.0, 0.0, 5));
            assert_eq!(got.iter().map(|t| &t.text[..]).collect::<Vec<_>>(), ["THIS WAS Q0TEST\nTO Q2TEST, THIS IS Q1TEST"], "{fs}");
        }
    }

    #[test]
    fn who_is_there_and_who_calls_whom() {
        let sent = ["Q0TEST!", "Q1T>Q2TESTER", "Q2TESTER>Q1T", "Q3TEST>Q4T:SEE YOU ON 14 MHZ", "Q3TEST>@?@:NET AT 18 UTC"];
        let s = Sender::new(&sent, 6, 1.3, FS).seconds();
        let got = read(&sound(&sent, 6, s, 40.0, 10.0, 0.0, 1));
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].kind, got[0].baud, got[0].shift_hz, got[0].middle_hz), ("ale", 125.0, 250.0, 31.25));
        let want = ["THIS WAS Q0TEST", "TO Q2TESTER, THIS IS Q1T", "TO Q1T, THIS IS Q2TESTER", "TO Q4T, MESSAGE, THIS IS Q3TEST", "TO @?@, \"NET AT 18 UTC\", THIS IS Q3TEST"];
        assert_eq!(got[0].text.lines().collect::<Vec<_>>(), want);
    }

    #[test]
    fn several_that_are_called() {
        let w = |kind, text: &[u8; 3]| Some(Word { kind, text: *text });
        let group = [w(THRU, b"Q1T"), w(REP, b"Q2T"), w(TO, b"Q1T"), w(REP, b"Q2T"), w(DATA, b"ES@"), w(TO, b"Q1T"), w(REP, b"Q2T"), w(DATA, b"ES@"), w(TIS, b"Q0T")];
        assert_eq!(said(&group), Some("TO Q1T, Q2TES, THIS IS Q0T".to_string()));
        // what a station measured isn't a message
        assert_eq!(said(&[w(TO, b"Q1T"), w(CMD, &[0x61, 0x12, 0x7f]), w(TIS, b"Q0T")]), Some("TO Q1T, THIS IS Q0T".to_string()));
    }

    #[test]
    fn words_that_got_lost() {
        let w = |kind, text: &[u8; 3]| Some(Word { kind, text: *text });
        // stations that scan are called with the first word alone, so there may be more of it
        assert_eq!(said(&[w(TO, b"Q1T"), w(TO, b"Q1T"), None, w(TIS, b"Q0T")]), Some("TO Q1T*, THIS IS Q0T".to_string()));
        assert_eq!(said(&[w(TO, b"Q1T"), None, w(TO, b"Q1T"), w(TIS, b"Q0T"), None]), Some("TO Q1T, THIS IS Q0T*".to_string()));
        assert_eq!(said(&[w(TO, b"Q1T"), w(TO, b"Q1T"), w(DATA, b"EST"), None]), Some("TO Q1TEST*, THIS IS *".to_string()));
        assert_eq!(said(&[w(TO, b"Q1T"), w(TO, b"Q1T"), w(DATA, b"ES@"), None]), Some("TO Q1TES, THIS IS *".to_string()));
        assert_eq!(said(&[None, w(TIS, b"Q0T"), None]), None);
        // a message that goes to one station isn't told, one for everybody is
        let message = |to: &[u8; 3]| said(&[w(TO, to), w(CMD, b"NET"), None, w(REP, b"UTC"), w(TIS, b"Q0T")]);
        assert_eq!(message(b"Q1T"), Some("TO Q1T, MESSAGE, THIS IS Q0T".to_string()));
        assert_eq!(message(b"@?@"), Some("TO @?@, \"NET*UTC\", THIS IS Q0T".to_string()));
    }

    #[test]
    fn stations_one_after_another_off_the_dial_and_through_fades() {
        let sent = ["Q0TEST>Q1TEST", "Q1TEST>Q0TEST"];
        for off in [-110.0, -47.0, 0.0, 16.0, 100.0] {
            let got = lines(&sound(&sent, 8, Sender::new(&sent, 8, 1.3, FS).seconds(), off, 6.0, 4.0, 5));
            assert_eq!(got, ["TO Q1TEST, THIS IS Q0TEST", "TO Q0TEST, THIS IS Q1TEST"], "{off} Hz");
        }
    }

    #[test]
    fn one_word_is_no_transmission() {
        let word = |kind, text: &[u8; 3]| Some(Word { kind, text: *text });
        let nonsense = [word(DATA, b"\0\x10\x08"), word(CMD, b"\0\x04\x04"), None, word(DATA, b"\0\x02H")];
        for first in [word(TWAS, b"0H@"), word(FROM, b"1SD"), word(TO, b"Q0T")] {
            let mut words = vec![first];
            words.extend(nonsense);
            assert_eq!(said(&words), None);
        }
        assert_eq!(said(&[word(TWAS, b"Q0A"), None, word(TWAS, b"Q0A")]).as_deref(), Some("THIS WAS Q0A"));
    }

    #[test]
    fn nothing_from_anything_else() {
        for (name, x) in crate::written::sounds::others(FS) {
            let got = read(&x);
            assert!(got.is_empty(), "{name}: {got:?}");
        }
        // tones by chance, as fast as these
        let mut g = Rng(8);
        let mut s = Sender { tones: (0..5_000).map(|_| Some((g.next() * 8.0) as u8 % 8)).collect(), step: 125.0 / FS, at: 0.0, fs: FS, phase: 0.0 };
        let x: Vec<f32> = s.next((40.0 * FS) as usize, 0.0).iter().map(|p| 0.2 * p.unwrap().sin() as f32).collect();
        assert!(read(&x).is_empty());
    }

    #[test]
    #[ignore]
    fn how_it_does() {
        for (name, fades_s) in [("steady", 0.0), ("fades", 3.0)] {
            for db in [-12.0, -10.0, -9.0, -8.0, -7.0, -6.0, -5.0, -4.0, -2.0, 0.0, 3.0, 6.0] {
                let one = |seed: u64| {
                    let all = ["Q0TEST!", "Q1TEST>Q2TEST", "Q2TEST>Q1TEST"];
                    let s = 5.0 * Sender::new(&all, 6, 1.3, FS).seconds();
                    let got = lines(&sound(&all, 6, s, 9.0 * seed as f64 - 30.0, db, fades_s, 40 + seed));
                    let want = ["THIS WAS Q0TEST", "TO Q2TEST, THIS IS Q1TEST", "TO Q1TEST, THIS IS Q2TEST"];
                    let right = got.iter().filter(|l| want.contains(&l.as_str())).count();
                    let part = got.iter().filter(|l| !want.contains(&l.as_str()) && l.ends_with('*')).count();
                    let wrong: Vec<_> = got.iter().filter(|l| !want.contains(&l.as_str()) && !l.ends_with('*')).cloned().collect();
                    (right, part, wrong)
                };
                let all: Vec<_> = std::thread::scope(|s| (0..8).map(|seed| s.spawn(move || one(seed))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
                let (right, part) = all.iter().fold((0, 0), |a, r| (a.0 + r.0, a.1 + r.1));
                let wrong: Vec<_> = all.into_iter().flat_map(|r| r.2).collect();
                println!("{name} {db} dB in 3 kHz: {:.0} % read, {part} in part, wrong: {wrong:?}", 100.0 * right as f64 / 120.0);
            }
        }
    }

    /// How alike copies are and how many tones are there where there is a word and where there is none, and what it costs.
    #[test]
    #[ignore]
    fn how_noise_agrees() {
        let sent = Word { kind: TIS, text: *b"Q0T" };
        let bits: Vec<Option<u8>> = tones(&sent).into_iter().map(Some).collect();
        for db in [None, Some(-9.0), Some(-7.0), Some(-5.0), Some(-3.0), Some(0.0)] {
            let mut g = Rng(3);
            let mut s = Sender { tones: bits.clone(), step: 125.0 / FS, at: 0.0, fs: FS, phase: 0.0 };
            let noise = (0.005 / 10f64.powf(db.unwrap_or(0.0) / 10.0) * (FS / 2.0) / 3_000.0).sqrt() as f32;
            let mut d = Decoder::new(FS);
            let (mut alike, mut there, mut right) = (Vec::new(), Vec::new(), 0);
            let mut best: Option<(u32, u32, Word)> = None;
            for _ in 0..200 {
                let x: Vec<f32> = s.next(FS as usize, 0.0).iter().map(|p| db.map_or(0.0, |_| 0.1 * p.unwrap().sin() as f32) + noise * g.gauss()).collect();
                d.low.process(&x, &mut d.sound);
                while d.look() {
                    // the word comes again and again, so one of these is in step
                    if let Some(c) = d.copies(d.now, OFF).filter(|_| db.is_some() || d.now % 7 == 0) {
                        let (word, there) = d.word(d.now, OFF, 0.0).unwrap();
                        let one = ((1000.0 * c.1) as u32, there, word);
                        best = best.filter(|b| db.is_some() && b.1 >= there).or(Some(one));
                    }
                    if db.is_none() && d.now % 7 == 0 || d.now % STEP == 0 {
                        if let Some((a, n, word)) = best.take() {
                            alike.push(a);
                            there.push(n);
                            right += u32::from(word == sent);
                        }
                    }
                }
            }
            let part = |v: &mut Vec<u32>| {
                v.sort();
                [0, 1, 10, 50, 90, 99, 100].map(|p| v[(p * v.len() / 100).min(v.len() - 1)])
            };
            println!("{db:?}: {} tried, {right} right, alike {:?}, there {:?}", there.len(), part(&mut alike), part(&mut there));
        }
    }
}
