//! JS8: radio amateurs' chat with the signal of FT8. A message is as many transmissions as it takes, and stations tell each
//! other by themselves how well they hear. After its program, JS8Call by Jordan Sherer, KN4CRD (GPL-3.0-or-later).
//!
//! It has the tones and the arrays of FT8, at four speeds, but the code of FT8 as it was at first: 72 bits, three that say
//! where in a message the transmission is, and a CRC of 12, together 87 of the 174 bits of a word. The generator follows from
//! the checks.
//!
//! A transmission begins with its kind:
//!
//! - 0 is a heartbeat or a call to everybody (CQ): a call sign of up to 11 characters and a locator;
//! - 1 and 2 are the two parts of a message where a call sign is longer than usual: who sends it, then whom it is for and what;
//! - 3 is a message from one to another: two usual call signs, one of 32 commands, a number;
//! - 4 is text, a Huffman code for each letter, and 6 is text by the numbers of its words in a dictionary of 262,144 words.
//!
//! The dictionary is 6 MB, so what comes that way is only marked with "…". And text is read only after a call to everybody or
//! to a group: what one amateur writes to another stays theirs, and so do the messages left with a station for somebody.

use std::sync::LazyLock;

use crate::ft8::{Decode, Mode};
use crate::ft8_fec::{Code, Sum, N};
use crate::ft8_message::{Calls, Message};

/// The bits that say something, with the three that say where in a message they are.
const MESSAGE: usize = 75;
const PAYLOAD: usize = 72;

/// Which bits of a word add up to zero, the parity bits first.
const SUMS: [Sum; 87] = [
    [0, 29, 59, 88, 117, 146, N], [1, 30, 60, 89, 118, 146, N], [2, 31, 61, 90, 119, 147, N],
    [3, 32, 62, 91, 120, 148, N], [1, 33, 63, 92, 121, 149, N], [4, 32, 64, 93, 122, 147, N],
    [5, 33, 65, 94, 123, 150, N], [6, 34, 66, 95, 119, 151, N], [7, 35, 67, 96, 124, 152, N],
    [8, 36, 68, 97, 125, 151, N], [9, 37, 69, 98, 126, 153, N], [10, 38, 70, 99, 125, 154, N],
    [11, 39, 60, 100, 127, 144, N], [9, 32, 59, 94, 127, 155, N], [12, 40, 71, 96, 125, 156, N],
    [12, 41, 72, 89, 128, 155, N], [13, 38, 73, 98, 129, 157, N], [14, 42, 74, 101, 130, 158, N],
    [15, 42, 70, 102, 117, 159, N], [16, 43, 75, 97, 129, 155, N], [17, 44, 59, 95, 131, 160, N],
    [18, 45, 72, 82, 132, 161, N], [11, 37, 76, 101, 133, 162, N], [18, 46, 77, 103, 134, 146, N],
    [0, 31, 76, 104, 135, 163, N], [19, 47, 72, 105, 122, 162, N], [20, 40, 78, 106, 136, 164, N],
    [21, 41, 65, 107, 137, 151, N], [17, 41, 79, 108, 138, 153, N], [22, 48, 80, 109, 134, 165, N],
    [15, 49, 81, 90, 128, 157, N], [2, 47, 62, 106, 123, 166, N], [5, 50, 66, 110, 133, 154, N],
    [23, 34, 76, 99, 121, 161, N], [19, 44, 75, 111, 139, 156, N], [20, 35, 63, 91, 129, 158, N],
    [7, 51, 82, 110, 117, 165, N], [20, 52, 83, 112, 137, 167, N], [24, 50, 78, 88, 121, 157, N],
    [21, 43, 74, 106, 132, 154, 171], [8, 53, 83, 89, 140, 168, N], [21, 53, 84, 109, 135, 160, N],
    [7, 36, 64, 101, 128, 169, N], [18, 38, 84, 113, 138, 149, N], [25, 54, 70, 92, 141, 166, N],
    [26, 55, 64, 95, 132, 159, 173], [27, 30, 85, 99, 116, 170, N], [27, 51, 69, 103, 131, 143, N],
    [23, 56, 67, 94, 136, 141, N], [6, 29, 71, 109, 142, 150, N], [3, 50, 75, 114, 126, 167, N],
    [15, 44, 86, 113, 124, 171, N], [14, 29, 85, 114, 122, 149, N], [22, 45, 63, 90, 143, 172, N],
    [22, 34, 74, 112, 144, 152, N], [13, 40, 86, 107, 116, 148, 169], [24, 39, 84, 93, 123, 158, N],
    [24, 57, 68, 115, 142, 173, N], [28, 42, 60, 115, 131, 161, N], [14, 57, 87, 111, 120, 163, N],
    [3, 58, 71, 113, 118, 162, 172], [26, 46, 85, 97, 133, 152, N], [4, 43, 77, 108, 140, N, N],
    [9, 45, 68, 102, 135, 164, N], [8, 49, 58, 92, 127, 163, N], [13, 56, 57, 108, 119, 165, N],
    [16, 54, 61, 115, 124, 153, N], [2, 53, 69, 100, 139, 169, N], [0, 35, 81, 107, 126, 173, N],
    [4, 52, 80, 104, 139, N, N], [28, 52, 66, 98, 141, 172, N], [17, 48, 73, 96, 114, 166, N],
    [1, 56, 62, 102, 137, 156, N], [25, 37, 78, 111, 134, 170, N], [10, 51, 65, 87, 118, 147, N],
    [19, 39, 67, 116, 140, 159, N], [10, 47, 80, 88, 145, 168, N], [28, 46, 79, 91, 145, 171, N],
    [5, 31, 86, 103, 144, 168, N], [26, 33, 73, 105, 130, 164, N], [11, 55, 83, 87, 138, N, N],
    [12, 55, 61, 110, 145, 170, N], [25, 36, 79, 104, 143, 150, N], [16, 30, 81, 112, 120, 160, N],
    [27, 48, 58, 93, 136, N, N], [6, 54, 82, 100, 130, 167, N], [23, 49, 77, 105, 142, 148, N],
];

/// x^12 + x^11 + x^10 + x^2 + x, without its first term, over the message and a zero; then some bits turned over.
fn crc(message: &[u8]) -> u16 {
    let bits = message.iter().copied().chain([0; 13]);
    42 ^ bits.fold(0, |r, b| {
        let next = r << 1 | b as u16;
        (if r >> 11 & 1 == 1 { next ^ 0xc06 } else { next }) & 0xfff
    })
}

static CODE: LazyLock<Code> = LazyLock::new(|| Code::parity_first(MESSAGE, &SUMS, crc));

const DIALS_HZ: [f64; 11] = [1.842e6, 3.578e6, 7.078e6, 10.13e6, 14.078e6, 18.104e6, 21.078e6, 24.922e6, 28.078e6, 50.318e6, 144.178e6];

const ONE_ARRAY: [(usize, &[u8]); 3] = [(0, &[4, 2, 5, 6, 1, 3, 0]), (36, &[4, 2, 5, 6, 1, 3, 0]), (72, &[4, 2, 5, 6, 1, 3, 0])];
const THREE_ARRAYS: [(usize, &[u8]); 3] = [(0, &[0, 6, 2, 3, 5, 4, 1]), (36, &[1, 5, 0, 2, 3, 6, 4]), (72, &[2, 5, 0, 6, 4, 1, 3])];

const fn speed(symbol_s: f64, slot_s: f64, piece_s: f64, arrays: &'static [(usize, &'static [u8])]) -> Mode {
    Mode {
        name: "js8",
        dials_hz: &DIALS_HZ,
        tones: 8,
        tone_hz: 1.0 / symbol_s,
        symbol_s,
        symbols: 79,
        arrays,
        blocks: &[7, 43],
        bits: 3,
        gray: &[0, 1, 2, 3, 4, 5, 6, 7],
        // it jumps from tone to tone
        bt: 40.0,
        ramp: 0.125,
        together: [1, 2, 3],
        code: &CODE,
        read,
        mixed: None,
        rate: 6400,
        piece_s,
        slot_s,
        arrays_heard: 8,
        least: 0.34,
    }
}

/// Its speeds, the usual one first: "normal", "fast", "turbo" and "slow".
pub static JS8: [Mode; 4] = [
    speed(0.16, 15.0, 25.6, &ONE_ARRAY),
    speed(0.1, 10.0, 16.0, &THREE_ARRAYS),
    speed(0.05, 6.0, 9.6, &THREE_ARRAYS),
    speed(0.32, 30.0, 51.2, &THREE_ARRAYS),
];

const LETTERS: &[u8; 39] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ /@";
/// Usual call signs, then a place left for a longer one, then groups.
const CALLS: u32 = 37 * 36 * 10 * 27 * 27 * 27;
const ELSEWHERE: &str = "<....>";
const GROUPS: [&str; 53] = [
    "@ALLCALL", "@JS8NET", "@DX/NA", "@DX/SA", "@DX/EU", "@DX/AS", "@DX/AF", "@DX/OC", "@DX/AN", "@REGION/1", "@REGION/2", "@REGION/3",
    "@GROUP/0", "@GROUP/1", "@GROUP/2", "@GROUP/3", "@GROUP/4", "@GROUP/5", "@GROUP/6", "@GROUP/7", "@GROUP/8", "@GROUP/9", "@COMMAND",
    "@CONTROL", "@NET", "@NTS", "@RESERVE/0", "@RESERVE/1", "@RESERVE/2", "@RESERVE/3", "@RESERVE/4", "@APRSIS", "@RAGCHEW", "@JS8", "@EMCOMM",
    "@ARES", "@MARS", "@AMRRON", "@RACES", "@RAYNET", "@RADAR", "@SKYWARN", "@CQ", "@HB", "@QSO", "@QSOPARTY", "@CONTEST", "@FIELDDAY", "@SOTA",
    "@IOTA", "@POTA", "@QRP", "@QRO",
];
const COMMANDS: [&str; 32] = [
    " SNR?", " DIT DIT", " NACK", " HEARING?", " GRID?", ">", " STATUS?", " STATUS", " HEARING", " MSG", " MSG TO:", " QUERY", " QUERY MSGS",
    " QUERY CALL", " ACK", " GRID", " INFO?", " INFO", " FB", " HW CPY?", " SK", " RR", " QSL?", " QSL", " CMD", " SNR", " NO", " YES", " 73",
    " HEARTBEAT SNR", " AGN?", "",
];
const SNR: usize = 25;
const HEARTBEAT_SNR: usize = 29;
const CQS: [&str; 8] = ["CQ CQ CQ", "CQ DX", "CQ QRP", "CQ CONTEST", "CQ FIELD", "CQ FD", "CQ CQ", "CQ"];
/// Locators of four characters, then commands, and at the end nothing.
const LOCATORS: u32 = 180 * 180;
const COMMANDS_FROM: u32 = LOCATORS + 10;
const NOTHING: u32 = 0x7fff;

/// The code of each letter in text.
const HUFFMAN: [(char, &str); 44] = [
    (' ', "01"), ('E', "100"), ('T', "1101"), ('A', "0011"), ('O', "11111"), ('I', "11100"), ('N', "10111"), ('S', "10100"), ('H', "00011"),
    ('R', "00000"), ('D', "111011"), ('L', "110011"), ('C', "110001"), ('U', "101101"), ('M', "101011"), ('W', "001011"), ('F', "001001"),
    ('G', "000101"), ('Y', "000011"), ('P', "1111011"), ('B', "1111001"), ('.', "1110100"), ('V', "1100101"), ('K', "1100100"),
    ('-', "1100001"), ('+', "1100000"), ('?', "1011001"), ('!', "1011000"), ('"', "1010101"), ('X', "1010100"), ('0', "0010101"),
    ('J', "0010100"), ('1', "0010001"), ('Q', "0010000"), ('2', "0001001"), ('Z', "0001000"), ('3', "0000101"), ('5', "0000100"),
    ('4', "11110101"), ('9', "11110100"), ('8', "11110001"), ('6', "11110000"), ('7', "11101011"), ('/', "11101010"),
];

/// What a transmission is of a message that takes several.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// The beginning, which says who sends it. What follows is to everybody or to a group if it is `open`.
    Head { open: bool },
    /// Whom it is for, after a beginning that said only who sends it.
    To { open: bool },
    Text(String),
    /// Text by the numbers of its words.
    Words,
}

fn number(bits: &[u8]) -> u64 {
    bits.iter().fold(0, |a, &b| a << 1 | b as u64)
}

/// Whether a call sign has the form that they have somewhere in the world: a digit within the first three places after a letter
/// or another digit, and letters at the end. One can have a country before it and a word after.
fn likely(call: &str) -> bool {
    let usual = |c: &str| {
        let c = c.as_bytes();
        let Some(last) = c.iter().rposition(u8::is_ascii_digit) else { return false };
        (3..=7).contains(&c.len()) && (1..=3).contains(&last) && last + 1 < c.len() && c[..last].iter().any(u8::is_ascii_alphabetic)
    };
    let parts: Vec<&str> = call.split('/').collect();
    parts.len() <= 3 && parts.iter().all(|p| !p.is_empty()) && parts.iter().any(|p| usual(p))
}

/// The 28 bits of a usual call sign or a group.
fn short(n: u32, portable: bool) -> Option<String> {
    if let Some(k) = n.checked_sub(CALLS) {
        return match k {
            0 => None,
            1 => Some(ELSEWHERE.into()),
            k => GROUPS.get(k as usize - 2).map(|g| g.to_string()),
        };
    }
    let end = |k: u32| LETTERS[10 + (n / 27u32.pow(k) % 27) as usize];
    let front = n / 27u32.pow(3);
    let c = [LETTERS[(front / 360) as usize], LETTERS[(front / 10 % 36) as usize], b'0' + (front % 10) as u8, end(2), end(1), end(0)];
    let call = std::str::from_utf8(&c).ok()?.trim().to_string();
    if call.contains(' ') || !likely(&call) {
        return None;
    }
    // two countries whose signs are longer have a place of their own
    let call = match (call.strip_prefix("3D0"), call.strip_prefix('Q')) {
        (Some(rest), _) => format!("3DA0{rest}"),
        (_, Some(rest)) if rest.starts_with(|c: char| c.is_ascii_alphabetic()) => format!("3X{rest}"),
        (_, Some(_)) => return None,
        _ => call,
    };
    Some(if portable { call + "/P" } else { call })
}

/// The 50 bits of any call sign: eleven characters, of which the fourth and the eighth are only a slash or nothing.
fn long(mut n: u64) -> Option<String> {
    let mut c = [b' '; 11];
    for k in (0..11).rev() {
        let base = [39, 38, 38, 2, 38, 38, 38, 2, 38, 38, 38][k];
        let d = (n % base) as usize;
        c[k] = if base == 2 { b" /"[d] } else { LETTERS[d] };
        n /= base;
    }
    let call: String = c.iter().filter(|&&c| c != b' ').map(|&c| c as char).collect();
    // a gap within one is noise
    let end = c.iter().rposition(|&c| c != b' ')?;
    let gap = (0..end).any(|k| c[k] == b' ' && k != 3 && k != 7);
    (n == 0 && !gap && (likely(&call) || call.starts_with('@'))).then_some(call)
}

fn locator(n: u32) -> Option<String> {
    let (x, y) = (179u32.checked_sub(n / 180)?, n % 180);
    let c = [b'A' + (x / 10) as u8, b'A' + (y / 10) as u8, b'0' + (x % 10) as u8, b'0' + (y % 10) as u8];
    Some(String::from_utf8_lossy(&c).to_string())
}

/// The bits of text, without the end that only fills up: a zero, then ones.
fn letters(bits: &[u8]) -> String {
    let mut bits = &bits[..bits.iter().rposition(|&b| b == 0).unwrap_or(0)];
    let mut text = String::new();
    while let Some((c, code)) = HUFFMAN.iter().find(|(_, code)| bits.len() >= code.len() && code.bytes().zip(bits).all(|(a, &b)| a - b'0' == b)) {
        text.push(*c);
        bits = &bits[code.len()..];
    }
    text
}

fn command(cmd: usize, n: u32) -> (String, Option<i32>) {
    let db = (n > 0).then_some(n as i32 - 31);
    match (cmd, db) {
        (SNR | HEARTBEAT_SNR, Some(db)) => (format!("{} {db:+03}", COMMANDS[cmd]), Some(db)),
        (_, Some(n)) => (format!("{} {n}", COMMANDS[cmd]), None),
        _ => (COMMANDS[cmd].into(), None),
    }
}

/// What a transmission says; none where that is nothing a program would send, as in a word found in noise.
fn read(bits: &[u8], _: &mut Calls) -> Option<Message> {
    let mut m = Message::default();
    let field = |at: usize, n: usize| number(&bits[at..at + n]);
    let kind = field(0, 3);
    // the third bit says that all 72 are numbers of words, as the faster speeds send them
    if bits[PAYLOAD] == 1 || kind >= 6 {
        (m.text, m.part) = ("…".into(), Some(Part::Words));
        return Some(m);
    }
    match kind {
        0..=2 => {
            let (call, n, last) = (long(field(3, 50))?, field(53, 16) as u32, field(69, 3) as usize);
            let place = n & NOTHING;
            m.locator = if place == NOTHING || kind == 2 { None } else { Some(locator(place)?) };
            let at = m.locator.as_ref().map_or(String::new(), |l| format!(" {l}"));
            if kind < 2 && call.starts_with('@') || kind > 0 && (last > 0 || n > NOTHING) {
                return None;
            }
            let open = kind == 0 || call.starts_with('@');
            m.part = Some(if kind == 2 { Part::To { open } } else { Part::Head { open } });
            match kind {
                0 => {
                    m.cq = n > NOTHING;
                    m.text = if m.cq { format!("{call}: @ALLCALL {}{at}", CQS[last]) } else { format!("{call}: @HB HEARTBEAT{at}") };
                    m.from = Some(call);
                }
                1 => {
                    m.text = format!("{call}:");
                    m.from = Some(call);
                }
                _ => {
                    let n = n.checked_sub(COMMANDS_FROM).filter(|&n| n < 256)?;
                    let (cmd, n) = match n {
                        0..32 => (n as usize, 0),
                        128..192 => (SNR, n - 128),
                        192.. => (HEARTBEAT_SNR, n - 192),
                        _ => return None,
                    };
                    let (said, db) = command(cmd, n);
                    m.text = format!("{call}{said}");
                    (m.to, m.report) = ((!open).then_some(call), db);
                }
            }
        }
        3 => {
            let (from, to) = (short(field(3, 28) as u32, bits[64] == 1)?, short(field(31, 28) as u32, bits[65] == 1)?);
            let (said, db) = command(field(59, 5) as usize, field(66, 6) as u32);
            if from.starts_with('@') {
                return None;
            }
            let open = to.starts_with('@');
            m.text = format!("{to}{said}");
            if from == ELSEWHERE {
                m.part = Some(Part::To { open });
            } else {
                m.text = format!("{from}: {}", m.text);
                (m.from, m.part) = (Some(from), Some(Part::Head { open }));
            }
            (m.to, m.report) = ((!open && to != ELSEWHERE).then_some(to), db);
        }
        _ => {
            m.text = letters(&bits[2..PAYLOAD]);
            m.part = Some(Part::Text(m.text.clone()));
        }
    }
    Some(m)
}

struct Talk {
    mode: &'static Mode,
    dial_hz: f64,
    audio_hz: f64,
    /// When its last transmission began.
    at_s: f64,
    from: String,
    text: String,
    open: bool,
    /// Nothing was said yet after who and to whom.
    fresh: bool,
}

/// Messages that are being sent, so that each transmission goes to who sends it.
#[derive(Default)]
pub struct Talks(Vec<Talk>);

impl Talks {
    /// Gives a transmission its sender and all that was said until now.
    pub fn follow(&mut self, d: &mut Decode) {
        let Some(part) = d.message.part.clone() else { return };
        // one may be missed
        self.0.retain(|t| d.at_s - t.at_s < 2.5 * t.mode.slot_s);
        let same = |t: &Talk| std::ptr::eq(t.mode, d.mode) && t.dial_hz == d.dial_hz && (t.audio_hz - d.audio_hz).abs() < d.mode.tone_hz;
        let found = self.0.iter().position(same);
        if let (Part::Head { open }, Some(from)) = (&part, &d.message.from) {
            found.map(|i| self.0.swap_remove(i));
            let text = d.message.text.clone();
            self.0.push(Talk { mode: d.mode, dial_hz: d.dial_hz, audio_hz: d.audio_hz, at_s: d.at_s, from: from.clone(), text, open: *open, fresh: true });
            return;
        }
        let Some(t) = found.map(|i| &mut self.0[i]) else { return };
        let missed = d.at_s - t.at_s > 1.5 * d.mode.slot_s;
        t.at_s = d.at_s;
        match part {
            Part::To { open } => {
                t.text = format!("{}: {}", t.from, d.message.text);
                (t.open, t.fresh) = (open, true);
            }
            // a word may go on from one to the next
            Part::Text(text) if t.open => {
                t.text += if missed { " … " } else if t.fresh { " " } else { "" };
                t.text += &text;
                t.fresh = false;
            }
            Part::Words if t.open && !t.text.ends_with('…') => t.text += " …",
            _ => {}
        }
        d.message.from = Some(t.from.clone());
        d.message.text = t.text.trim_end().into();
    }
}

fn put(bits: &mut Vec<u8>, n: u64, count: usize) {
    bits.extend((0..count).rev().map(|k| (n >> k) as u8 & 1));
}

/// Where in a message a transmission is.
fn placed(mut bits: Vec<u8>, first: bool, last: bool) -> Vec<u8> {
    bits.extend([0, last as u8, first as u8]);
    bits
}

fn write_long(call: &str) -> Option<u64> {
    let mut c = call.as_bytes().to_vec();
    for k in [3, 7] {
        if c.len() > k && c[k] != b'/' {
            c.insert(k, b' ');
        }
    }
    c.resize(11, b' ');
    c.iter().enumerate().try_fold(0, |n, (k, c)| {
        Some(if k == 3 || k == 7 { 2 * n + (*c == b'/') as u64 } else { 38 * n + LETTERS.iter().position(|l| l == c)? as u64 })
    })
}

fn write_short(call: &str) -> Option<u64> {
    if let Some(k) = GROUPS.iter().position(|g| *g == call) {
        return Some(CALLS as u64 + 2 + k as u64);
    }
    // the digit is the third
    let c = if call.as_bytes().get(2)?.is_ascii_digit() { format!("{call:<6}") } else { format!(" {call:<5}") };
    let d: Vec<u64> = c.bytes().map(|c| LETTERS.iter().position(|&l| l == c).map(|p| p as u64)).collect::<Option<_>>()?;
    let &[a, b, c, x, y, z] = &d[..] else { return None };
    Some((((((a * 36 + b) * 10 + c) * 27 + x - 10) * 27) + y - 10) * 27 + z - 10)
}

fn write_locator(l: &str) -> Option<u64> {
    let &[a, b, c, d] = l.as_bytes() else { return None };
    let (x, y) = ((a - b'A') * 10 + c - b'0', (b - b'A') * 10 + d - b'0');
    Some((179 - x as u64) * 180 + y as u64)
}

/// For the demo and tests: a heartbeat, or a call to everybody with the words of `CQS`.
pub fn call(call: &str, cq: Option<usize>, locator: &str) -> Option<Vec<u8>> {
    let n = write_locator(locator)? | (cq.is_some() as u64) << 15;
    let mut b = Vec::new();
    [(0, 3), (write_long(call)?, 50), (n, 16), (cq.unwrap_or(0) as u64, 3)].into_iter().for_each(|(n, k)| put(&mut b, n, k));
    Some(placed(b, true, true))
}

/// One to another or to a group: a command as in `COMMANDS`, with how well the other is heard.
pub fn to(from: &str, to: &str, cmd: &str, db: Option<i32>, last: bool) -> Option<Vec<u8>> {
    let cmd = COMMANDS.iter().position(|c| *c == cmd)?;
    let mut b = Vec::new();
    put(&mut b, 3, 3);
    put(&mut b, write_short(from)?, 28);
    put(&mut b, write_short(to)?, 28);
    put(&mut b, cmd as u64, 5);
    put(&mut b, db.map_or(0, |db| (db + 31) as u64), 8);
    Some(placed(b, true, last))
}

/// Text in as many transmissions as it takes.
pub fn text(text: &str) -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = vec![vec![1, 0]];
    for c in text.chars() {
        let Some((_, code)) = HUFFMAN.iter().find(|h| h.0 == c) else { continue };
        // a zero has to come after it
        if all.last().unwrap().len() + code.len() >= PAYLOAD {
            all.push(vec![1, 0]);
        }
        all.last_mut().unwrap().extend(code.bytes().map(|b| b - b'0'));
    }
    let n = all.len();
    let whole = |(k, mut b): (usize, Vec<u8>)| {
        b.push(0);
        b.resize(PAYLOAD, 1);
        placed(b, false, k + 1 == n)
    };
    all.into_iter().enumerate().map(whole).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ft8::tests::{air_of, hear, texts};

    #[test]
    fn the_generator_of_its_authors() {
        // the parity bits that the first bits of the message turn, as the first rows of the generator had them in FT8 then
        let rows: Vec<[u8; 174]> = (0..87).map(|k| CODE.word(&std::array::from_fn::<u8, 87, _>(|i| (i == k) as u8))).collect();
        for (p, row) in [0x23bba830e23b6b6f50982e_u128, 0x1f8e55da218c5df3309052, 0xca7b3217cd92bd59a5ae20].into_iter().enumerate() {
            assert!((0..87).all(|k| rows[k][p] == (row >> (87 - k)) as u8 & 1), "{p}");
        }
    }

    #[test]
    fn what_a_transmission_says() {
        let read = |b: &[u8]| read(b, &mut Calls::default()).unwrap();
        let m = read(&call("K1ABC", None, "FN42").unwrap());
        assert_eq!((m.text.as_str(), m.from.as_deref(), m.locator.as_deref(), m.cq), ("K1ABC: @HB HEARTBEAT FN42", Some("K1ABC"), Some("FN42"), false));
        let m = read(&call("EA8/DL5QRP", Some(1), "IL18").unwrap());
        assert_eq!((m.text.as_str(), m.cq), ("EA8/DL5QRP: @ALLCALL CQ DX IL18", true));
        let m = read(&to("K1ABC", "G0XYZ", " SNR", Some(-12), true).unwrap());
        assert_eq!((m.text.as_str(), m.to.as_deref(), m.report, m.part), ("K1ABC: G0XYZ SNR -12", Some("G0XYZ"), Some(-12), Some(Part::Head { open: false })));
        let m = read(&to("SP9ABC", "@ALLCALL", "", None, false).unwrap());
        assert_eq!((m.text.as_str(), m.to, m.part), ("SP9ABC: @ALLCALL", None, Some(Part::Head { open: true })));
        let said = text("GOOD EVENING FROM THE LAKE, 73!");
        let all: Vec<String> = said.iter().map(|b| read(b).text).collect();
        assert!(all.len() > 1 && all.concat() == "GOOD EVENING FROM THE LAKE 73!", "{all:?}");
        assert!((0..LOCATORS).step_by(77).all(|n| write_locator(&locator(n).unwrap()) == Some(n as u64)));
    }

    #[test]
    fn a_call_sign_that_is_too_long() {
        // who, then whom and what
        let two = |kind: u64, call: &str, n: u64| {
            let mut b = Vec::new();
            [(kind, 3), (write_long(call).unwrap(), 50), (n, 16), (0, 3)].into_iter().for_each(|(n, k)| put(&mut b, n, k));
            placed(b, kind == 1, kind == 2)
        };
        let mode = &JS8[0];
        let (first, second) = (two(1, "PJ4/K1ABC", write_locator("FK52").unwrap()), two(2, "W9XYZ", COMMANDS_FROM as u64 + 128 + 31 - 7));
        let mut d = hear(mode, &air_of(mode, 32.0, &[(first, 1.5, 900.0, -8.0), (second, 16.5, 900.0, -8.0)], 3));
        assert_eq!(texts(&d), ["PJ4/K1ABC:", "W9XYZ SNR -07"]);
        let mut talks = Talks::default();
        d.iter_mut().for_each(|d| talks.follow(d));
        assert_eq!((texts(&d)[1], d[1].message.from.as_deref()), ("PJ4/K1ABC: W9XYZ SNR -07", Some("PJ4/K1ABC")));
    }

    /// Text goes to everybody in one, and to one in the other.
    #[test]
    fn what_is_said_to_everybody_and_to_one() {
        let mode = &JS8[1];
        let mut signals = Vec::new();
        for (from, whom, hz, words) in [("K1ABC", "@ALLCALL", 700.0, "ANTENNA TEST ON THE HILL TODAY"), ("G0XYZ", "W9XYZ", 1500.0, "SEE YOU AT THE LAKE AT NOON")] {
            let head = to(from, whom, "", None, false).unwrap();
            for (k, bits) in std::iter::once(head).chain(text(words)).enumerate() {
                signals.push((bits, 1.2 + 10.0 * k as f64, hz, -10.0));
            }
        }
        let mut d = hear(mode, &air_of(mode, 44.0, &signals, 4));
        let mut talks = Talks::default();
        d.iter_mut().for_each(|d| talks.follow(d));
        let last = |call: &str| d.iter().filter(|d| d.message.from.as_deref() == Some(call)).last().unwrap().message.text.clone();
        assert_eq!((last("K1ABC"), last("G0XYZ")), ("K1ABC: @ALLCALL ANTENNA TEST ON THE HILL TODAY".into(), "G0XYZ: W9XYZ".into()));
        assert_eq!(d.len(), signals.len());
    }

    #[test]
    fn all_speeds() {
        for mode in &JS8 {
            let signals = [("K1ABC", 1.3, 800.0), ("G0XYZ", 1.9, 1900.0)].map(|(c, at, hz)| (call(c, None, "FN42").unwrap(), at, hz, 7.0 + 10.0 * (mode.tone_hz / 200.0).log10()));
            let mut d = hear(mode, &air_of(mode, 32.0, &signals, 5));
            d.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
            assert_eq!(texts(&d), ["K1ABC: @HB HEARTBEAT FN42", "G0XYZ: @HB HEARTBEAT FN42"], "{}", mode.slot_s);
            for (d, (_, at, hz, db)) in d.iter().zip(&signals) {
                assert!((d.at_s - at).abs() < 0.02 && (d.audio_hz - hz).abs() < 0.1 * mode.tone_hz && (d.db as f64 - db).abs() < 1.5, "{} {} {} {}", mode.slot_s, d.at_s, d.audio_hz, d.db);
            }
        }
    }

    /// `cargo test --profile ci --lib js8::tests::how_it_does -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn how_it_does() {
        for (mode, from) in JS8.iter().zip([-18.0, -16.0, -13.0, -21.0]) {
            for db in (0..5).map(|k| from - k as f64) {
                let (mut read, mut wrong) = (0, 0);
                for seed in 0..5 {
                    let own: Vec<String> = (0..5).map(|k| format!("K{k}ABC: @HB HEARTBEAT FN4{k}")).collect();
                    let signals: Vec<_> = (0..5).map(|k| (call(&format!("K{k}ABC"), None, &format!("FN4{k}")).unwrap(), 1.5 + 0.13 * k as f64, 300.0 + 451.3 * k as f64, db)).collect();
                    let d = hear(mode, &air_of(mode, 32.0, &signals, 100 + seed));
                    read += texts(&d).iter().filter(|t| own.iter().any(|o| o == *t)).count();
                    wrong += texts(&d).iter().filter(|t| !own.iter().any(|o| o == *t)).count();
                }
                println!("{} s at {db} dB: {read} of 25, {wrong} wrong", mode.slot_s);
            }
            let t = std::time::Instant::now();
            let d = hear(mode, &air_of(mode, 1200.0, &[], 5));
            println!("twenty minutes of noise in {:?}: {:?}", t.elapsed(), texts(&d));
        }
    }
}
