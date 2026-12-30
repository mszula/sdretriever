//! What the 77 bits of an FT8 or FT4 message say. After Franke, Somerville and Taylor, "The FT4 and FT8 Communication
//! Protocols" (QEX, July 2020), and the numbers of the alphabets, the hash and the reports in the programs it refers to.
//!
//! A call sign that is longer than usual is sent whole in some messages and as a hash in others, so `Calls` remembers
//! those that were heard, and a hash of one that wasn't is `<...>`. The last three bits, and for the type 0 the three before
//! them, say what kind of message it is.

use crate::ft8_fec::MESSAGE;

type Bits = [u8; MESSAGE];

/// Words like CQ, then hashes of 22 bits, then the usual call signs.
const TOKENS: u32 = 2_063_592;
const HASHES: u32 = 1 << 22;
/// Locators of four characters, then blank, RRR, RR73, 73 and reports.
const LOCATORS: u32 = 32_400;
const LETTERS: &[u8; 38] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ/";
const TEXT: &[u8; 42] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    /// As the programs of radio amateurs spell it.
    pub text: String,
    /// Who sends it, where it says so.
    pub from: Option<String>,
    /// Whom it is for; none in a call to everybody.
    pub to: Option<String>,
    /// Where they are, four or six characters.
    pub locator: Option<String>,
    /// How well they hear the other, dB.
    pub report: Option<i32>,
    /// A call to everybody.
    pub cq: bool,
    /// Only in JS8.
    pub part: Option<crate::js8::Part>,
}

/// The call signs heard lately, the last at the end.
#[derive(Default)]
pub struct Calls(Vec<(u32, String)>);

impl Calls {
    const MOST: usize = 2000;

    pub fn learn(&mut self, call: &str) {
        let hash = hash22(call);
        self.0.retain(|c| c.0 != hash);
        if self.0.len() >= Self::MOST {
            self.0.remove(0);
        }
        self.0.push((hash, call.to_string()));
    }

    /// Who has this hash of `bits` bits. In the brackets that go around a call sign known only that way.
    fn of(&self, hash: u32, bits: u32) -> Option<&str> {
        self.0.iter().rev().find(|c| c.0 >> (22 - bits) == hash).map(|c| c.1.as_str())
    }
}

/// The highest bits of a product with a prime, as all programs do it.
fn hash22(call: &str) -> u32 {
    let n = (0..11).fold(0u64, |n, k| n * 38 + call.as_bytes().get(k).and_then(|c| LETTERS.iter().position(|l| l == c)).unwrap_or(0) as u64);
    (n.wrapping_mul(47_055_833_459) >> 42) as u32
}

struct Reader<'a> {
    bits: &'a Bits,
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> u64 {
        let v = self.bits[self.at..self.at + n].iter().fold(0, |a, &b| a << 1 | b as u64);
        self.at += n;
        v
    }
}

enum Who {
    /// CQ, DE or QRZ, with what follows it.
    Word(String),
    Call(String),
    /// One known by its hash, or not.
    Hashed(Option<String>),
}

impl Who {
    fn text(&self) -> String {
        match self {
            Who::Word(w) | Who::Call(w) => w.clone(),
            Who::Hashed(Some(c)) => format!("<{c}>"),
            Who::Hashed(None) => "<...>".into(),
        }
    }

    fn call(&self) -> Option<String> {
        match self {
            Who::Call(c) | Who::Hashed(Some(c)) => Some(c.clone()),
            _ => None,
        }
    }
}

/// `n` in as many digits of `alphabet` as there are in `N`, the first the highest.
fn digits<const N: usize>(mut n: u128, alphabet: &[u8]) -> String {
    let mut c = [0; N];
    for d in c.iter_mut().rev() {
        *d = alphabet[(n % alphabet.len() as u128) as usize];
        n /= alphabet.len() as u128;
    }
    String::from_utf8_lossy(&c).trim().to_string()
}

/// A usual call sign: up to two characters, a digit, up to three letters.
fn usual(mut n: u32) -> Option<String> {
    let mut c = [b' '; 6];
    for (k, d) in c.iter_mut().enumerate().rev() {
        let alphabet = match k {
            0 => &LETTERS[..37],
            1 => &LETTERS[1..37],
            2 => &LETTERS[1..11],
            // a space, then the letters
            _ => b" ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        };
        *d = alphabet[n as usize % alphabet.len()];
        n /= alphabet.len() as u32;
    }
    let call = std::str::from_utf8(&c).ok()?.trim().to_string();
    // nobody has a sign with a gap, one without letters at its end, or one of digits alone before it
    if n > 0 || call.contains(' ') || c[3] == b' ' || c[..2].iter().all(|c| !c.is_ascii_alphabetic()) {
        return None;
    }
    // two countries whose signs are longer have a place of their own
    if let Some(rest) = call.strip_prefix("3D0") {
        return Some(format!("3DA0{rest}"));
    }
    match call.strip_prefix('Q') {
        Some(rest) if rest.starts_with(|c: char| c.is_ascii_alphabetic()) => Some(format!("3X{rest}")),
        Some(_) => None,
        None => Some(call),
    }
}

fn who(n: u32, suffix: Option<&str>, calls: &Calls) -> Option<Who> {
    Some(match n {
        0 => Who::Word("DE".into()),
        1 => Who::Word("QRZ".into()),
        2 => Who::Word("CQ".into()),
        3..=1002 => Who::Word(format!("CQ {:03}", n - 3)),
        1003..=532_443 => Who::Word(format!("CQ {}", digits::<4>((n - 1003) as u128, b" ABCDEFGHIJKLMNOPQRSTUVWXYZ"))),
        _ if n < TOKENS => return None,
        _ if n < TOKENS + HASHES => Who::Hashed(calls.of(n - TOKENS, 22).map(str::to_string)),
        _ => Who::Call(usual(n - TOKENS - HASHES)? + suffix.unwrap_or_default()),
    })
}

fn locator(n: u32) -> String {
    let c = [b'A' + (n / 1800) as u8, b'A' + (n / 100 % 18) as u8, b'0' + (n / 10 % 10) as u8, b'0' + (n % 10) as u8];
    String::from_utf8_lossy(&c).to_string()
}

/// What a message says; none where that is nothing a program would send, as in a word found in noise.
pub fn read(bits: &Bits, calls: &mut Calls) -> Option<Message> {
    let mut r = Reader { bits, at: 0 };
    let kind = bits[74..].iter().fold(0, |a, &b| a << 1 | b);
    let sub = bits[71..74].iter().fold(0, |a, &b| a << 1 | b);
    let mut m = Message::default();
    match (kind, sub) {
        (0, 0) => {
            let n = (r.take(64) as u128) << 7 | r.take(7) as u128;
            m.text = digits::<13>(n, TEXT);
            // 42^13 is less than 2^71
            if n >= 42u128.pow(13) || m.text.is_empty() {
                return None;
            }
        }
        (0, 1) => {
            // to two at once: the first has been heard, the second is
            let (a, b) = (who(r.take(28) as u32, None, calls)?, who(r.take(28) as u32, None, calls)?);
            let from = Who::Hashed(calls.of(r.take(10) as u32, 10).map(str::to_string));
            let report = 2 * r.take(5) as i32 - 30;
            m.text = format!("{} RR73; {} {} {report:+03}", a.text(), b.text(), from.text());
            (m.from, m.to, m.report) = (from.call(), b.call(), Some(report));
        }
        (0, 3 | 4) => {
            let (to, from) = (who(r.take(28) as u32, None, calls)?, who(r.take(28) as u32, None, calls)?);
            let roger = if r.take(1) == 1 { "R " } else { "" };
            let transmitters = r.take(4) + if sub == 3 { 1 } else { 17 };
            let class = (b'A' + r.take(3) as u8) as char;
            m.text = format!("{} {} {roger}{transmitters}{class}", to.text(), from.text());
            (m.from, m.to) = (from.call(), to.call());
        }
        (0, 5) => m.text = format!("{:X}", (r.take(64) as u128) << 7 | r.take(7) as u128),
        (1 | 2, _) => {
            let suffix = if kind == 1 { "/R" } else { "/P" };
            let mut next = || {
                let n = r.take(28) as u32;
                let s = (r.take(1) == 1).then_some(suffix);
                who(n, s, calls)
            };
            let (to, from) = (next()?, next()?);
            let roger = r.take(1) == 1;
            let n = r.take(15) as u32;
            let last = match n.checked_sub(LOCATORS) {
                None => locator(n),
                Some(0 | 1) => String::new(),
                Some(2) => "RRR".into(),
                Some(3) => "RR73".into(),
                Some(4) => "73".into(),
                Some(n) => {
                    let db = n as i32 - 35;
                    let db = if db > 50 { db - 101 } else { db };
                    m.report = Some(db);
                    format!("{db:+03}")
                }
            };
            // the one who sends it is somebody
            if matches!(from, Who::Word(_)) {
                return None;
            }
            // RR73 is a place in the sea by the North Pole, and always means the other thing
            m.locator = (n < LOCATORS && last != "RR73").then(|| last.clone());
            m.cq = matches!(&to, Who::Word(w) if w.starts_with("CQ"));
            (m.from, m.to) = (from.call(), to.call());
            let roger = match (roger, m.report) {
                (true, Some(_)) => " R",
                (true, None) => " R ",
                _ => " ",
            };
            m.text = format!("{} {}{roger}{last}", to.text(), from.text()).trim_end().to_string();
        }
        (3, _) => {
            let thanks = if r.take(1) == 1 { "TU; " } else { "" };
            let (to, from) = (who(r.take(28) as u32, None, calls)?, who(r.take(28) as u32, None, calls)?);
            let roger = if r.take(1) == 1 { "R " } else { "" };
            let report = r.take(3) + 2;
            let n = r.take(13);
            // above 8000 it is a state or a province
            let serial = if (1..8000).contains(&n) { format!(" {n:04}") } else { String::new() };
            m.text = format!("{thanks}{} {} {roger}5{report}9{serial}", to.text(), from.text());
            (m.from, m.to) = (from.call(), to.call());
        }
        (4, _) => {
            let other = Who::Hashed(calls.of(r.take(12) as u32, 12).map(str::to_string));
            let whole = digits::<11>(r.take(58) as u128, LETTERS);
            let second = r.take(1) == 1;
            let last = ["", " RRR", " RR73", " 73"][r.take(2) as usize];
            m.cq = r.take(1) == 1;
            if whole.len() < 3 || whole.contains(' ') || !whole.bytes().any(|c| c.is_ascii_digit()) {
                return None;
            }
            let whole = Who::Call(whole);
            let (to, from) = if second { (whole, other) } else { (other, whole) };
            m.from = from.call();
            if m.cq {
                m.text = format!("CQ {}", from.text());
            } else {
                m.text = format!("{} {}{last}", to.text(), from.text());
                m.to = to.call();
            }
        }
        (5, _) => {
            let to = Who::Hashed(calls.of(r.take(12) as u32, 12).map(str::to_string));
            let from = Who::Hashed(calls.of(r.take(22) as u32, 22).map(str::to_string));
            let roger = if r.take(1) == 1 { "R " } else { "" };
            let (report, serial, place) = (r.take(3) + 2, r.take(11), r.take(25) as u32);
            if place >= LOCATORS * 576 {
                return None;
            }
            let place = locator(place / 576) + &String::from_utf8_lossy(&[b'A' + (place / 24 % 24) as u8, b'A' + (place % 24) as u8]);
            m.text = format!("{} {} {roger}5{report}{serial:04} {place}", to.text(), from.text());
            (m.from, m.to, m.locator) = (from.call(), to.call(), Some(place));
        }
        _ => return None,
    }
    [&m.from, &m.to].into_iter().flatten().for_each(|c| calls.learn(c));
    Some(m)
}

fn put(bits: &mut Vec<u8>, v: u128, n: usize) {
    bits.extend((0..n).rev().map(|k| (v >> k) as u8 & 1));
}

fn number(s: &str, alphabet: &[u8]) -> Option<u128> {
    s.bytes().try_fold(0u128, |n, c| Some(n * alphabet.len() as u128 + alphabet.iter().position(|&l| l == c)? as u128))
}

/// The 28 bits of CQ or a usual call sign.
fn write_who(s: &str) -> Option<u32> {
    if s == "CQ" {
        return Some(2);
    }
    let b = s.as_bytes();
    // the digit is the third
    let c = if b.get(2)?.is_ascii_digit() { format!("{s:<6}") } else { format!(" {s:<5}") };
    let c = c.as_bytes();
    if c.len() != 6 || !c[2].is_ascii_digit() {
        return None;
    }
    let at = |c: u8, alphabet: &[u8]| alphabet.iter().position(|&l| l == c).map(|p| p as u32);
    let mut n = at(c[0], &LETTERS[..37])? * 36 + at(c[1], &LETTERS[1..37])?;
    n = n * 10 + at(c[2], &LETTERS[1..11])?;
    for &c in &c[3..] {
        n = n * 27 + at(c, b" ABCDEFGHIJKLMNOPQRSTUVWXYZ")?;
    }
    Some(TOKENS + HASHES + n)
}

/// The bits of a message, for the demo and tests: `CQ N0CALL JO90`, `K1ABC W9XYZ -11`, `K1ABC W9XYZ R-11`, `CQ PJ4/K1ABC`, or any
/// text of 13 characters.
pub fn write(text: &str) -> Option<Bits> {
    let mut bits = Vec::new();
    let words: Vec<&str> = text.split(' ').collect();
    if let [to, from, rest @ ..] = &words[..]
        && let (Some(to), Some(from)) = (write_who(to), write_who(from))
        && rest.len() < 2
    {
        let last = rest.first().copied().unwrap_or_default();
        let (roger, last) = match last.strip_prefix('R') {
            Some(l) if l.starts_with(['+', '-']) => (1, l),
            _ => (0, last),
        };
        let n = match last {
            "" => LOCATORS + 1,
            "RRR" => LOCATORS + 2,
            "RR73" => LOCATORS + 3,
            "73" => LOCATORS + 4,
            l if l.starts_with(['+', '-']) => (LOCATORS as i32 + 35 + l.parse::<i32>().ok()?) as u32,
            l => {
                let &[a, b, c, d] = l.as_bytes() else { return None };
                ((a - b'A') as u32 * 18 + (b - b'A') as u32) * 100 + (c - b'0') as u32 * 10 + (d - b'0') as u32
            }
        };
        put(&mut bits, to as u128, 28);
        put(&mut bits, 0, 1);
        put(&mut bits, from as u128, 28);
        put(&mut bits, 0, 1);
        put(&mut bits, roger, 1);
        put(&mut bits, n as u128, 15);
        put(&mut bits, 1, 3);
    } else if let ["CQ", call] = &words[..] {
        put(&mut bits, 0, 12);
        put(&mut bits, number(call, LETTERS)?, 58);
        put(&mut bits, 0b0001, 4);
        put(&mut bits, 4, 3);
    } else {
        // to the right, the spaces before it are zeros
        put(&mut bits, number(text, TEXT)?, 71);
        put(&mut bits, 0, 6);
    }
    bits.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there_and_back(text: &str, calls: &mut Calls) -> Message {
        let m = read(&write(text).unwrap(), calls).unwrap();
        assert_eq!(m.text, text);
        m
    }

    fn bits(fields: &[(u128, usize)]) -> Bits {
        let mut b = Vec::new();
        fields.iter().for_each(|&(v, n)| put(&mut b, v, n));
        b.try_into().unwrap()
    }

    #[test]
    fn a_contact_from_call_to_goodbye() {
        let mut calls = Calls::default();
        let m = there_and_back("CQ K1ABC FN42", &mut calls);
        assert_eq!((m.from.as_deref(), m.to, m.locator.as_deref(), m.cq), (Some("K1ABC"), None, Some("FN42"), true));
        let m = there_and_back("K1ABC G0XYZ IO91", &mut calls);
        assert_eq!((m.from.as_deref(), m.to.as_deref(), m.cq), (Some("G0XYZ"), Some("K1ABC"), false));
        assert_eq!(there_and_back("G0XYZ K1ABC -19", &mut calls).report, Some(-19));
        assert_eq!(there_and_back("K1ABC G0XYZ R+02", &mut calls).report, Some(2));
        assert_eq!(there_and_back("G0XYZ K1ABC RR73", &mut calls).locator, None);
        there_and_back("K1ABC G0XYZ 73", &mut calls);
        there_and_back("TNX BOB 73 GL", &mut calls);
        there_and_back("SP9ABC WA9XYZ", &mut calls);
    }

    #[test]
    fn numbers_of_the_paper() {
        // its Table 7
        let of = |n: u32| who(n, None, &Calls::default()).map(|w| w.text());
        for (n, text) in [(0, "DE"), (1, "QRZ"), (2, "CQ"), (3, "CQ 000"), (1002, "CQ 999"), (1004, "CQ A"), (1029, "CQ Z"), (1031, "CQ AA"),
            (1731, "CQ ZZ"), (1760, "CQ AAA"), (20_685, "CQ ZZZ"), (21_443, "CQ AAAA"), (532_443, "CQ ZZZZ"), (TOKENS, "<...>")] {
            assert_eq!(of(n).as_deref(), Some(text));
        }
        assert_eq!(TOKENS + HASHES, 6_257_896);
        assert_eq!(of(1_000_000), None);
    }

    #[test]
    fn long_signs_and_their_hashes() {
        let mut calls = Calls::default();
        let hash = hash22("PJ4/K1ABC") as u128;
        let k1 = write_who("W9XYZ").unwrap() as u128;
        // to somebody who was not heard yet
        let report = bits(&[(TOKENS as u128 + hash, 28), (0, 1), (k1, 28), (0, 1), (0, 1), (LOCATORS as u128 + 35 - 7, 15), (1, 3)]);
        assert_eq!(read(&report, &mut calls).unwrap().text, "<...> W9XYZ -07");
        assert!(there_and_back("CQ PJ4/K1ABC", &mut calls).cq);
        let m = read(&report, &mut calls).unwrap();
        assert_eq!((m.text.as_str(), m.to.as_deref()), ("<PJ4/K1ABC> W9XYZ -07", Some("PJ4/K1ABC")));
        let long = number("PJ4/K1ABC", LETTERS).unwrap();
        let bye = bits(&[(hash22("W9XYZ") as u128 >> 10, 12), (long, 58), (0, 1), (2, 2), (0, 1), (4, 3)]);
        assert_eq!(read(&bye, &mut calls).unwrap().text, "<W9XYZ> PJ4/K1ABC RR73");
        let back = bits(&[(hash22("W9XYZ") as u128 >> 10, 12), (long, 58), (1, 1), (3, 2), (0, 1), (4, 3)]);
        let m = read(&back, &mut calls).unwrap();
        assert_eq!((m.text.as_str(), m.from.as_deref()), ("PJ4/K1ABC <W9XYZ> 73", Some("W9XYZ")));
    }

    #[test]
    fn the_other_kinds() {
        let mut calls = Calls::default();
        let (a, b) = (write_who("K1ABC").unwrap() as u128, write_who("W9XYZ").unwrap() as u128);
        calls.learn("KH1/KH7Z");
        let two = bits(&[(a, 28), (b, 28), (hash22("KH1/KH7Z") as u128 >> 12, 10), (11, 5), (1, 3), (0, 3)]);
        assert_eq!(read(&two, &mut calls).unwrap().text, "K1ABC RR73; W9XYZ <KH1/KH7Z> -08");
        let field = bits(&[(b, 28), (a, 28), (1, 1), (0, 4), (1, 3), (0, 7), (4, 3), (0, 3)]);
        assert_eq!(read(&field, &mut calls).unwrap().text, "W9XYZ K1ABC R 17B");
        let telemetry = bits(&[(0x12_3456_789A_BCDE_F012, 71), (5, 3), (0, 3)]);
        assert_eq!(read(&telemetry, &mut calls).unwrap().text, "123456789ABCDEF012");
        let rover = bits(&[(a, 28), (1, 1), (b, 28), (1, 1), (1, 1), (4 * 1800 + 13 * 100 + 37, 15), (1, 3)]);
        assert_eq!(read(&rover, &mut calls).unwrap().text, "K1ABC/R W9XYZ/R R EN37");
        let contest = bits(&[(1, 1), (a, 28), (b, 28), (0, 1), (5, 3), (13, 13), (3, 3)]);
        assert_eq!(read(&contest, &mut calls).unwrap().text, "TU; K1ABC W9XYZ 579 0013");
        ["G4ABC", "PA9XYZ"].iter().for_each(|c| calls.learn(c));
        let place = (9 * 1800 + 14 * 100 + 22) * 576 + 3 * 24 + 1;
        let vhf = bits(&[(hash22("G4ABC") as u128 >> 10, 12), (hash22("PA9XYZ") as u128, 22), (1, 1), (5, 3), (7, 11), (place, 25), (5, 3)]);
        assert_eq!(read(&vhf, &mut calls).unwrap().text, "<G4ABC> <PA9XYZ> R 570007 JO22DB");
    }

    #[test]
    fn nonsense_is_nothing() {
        let mut calls = Calls::default();
        // a call from CQ, a kind that isn't there, a sign with a gap
        assert_eq!(read(&bits(&[(2, 28), (0, 1), (2, 28), (0, 1), (0, 1), (5, 15), (1, 3)]), &mut calls), None);
        assert_eq!(read(&bits(&[(7, 74), (7, 3)]), &mut calls), None);
        assert_eq!(usual(27 * 27 * 27 * 5), None);
    }
}
