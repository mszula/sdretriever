//! Cell Broadcast: short messages a mobile network sends to everybody in a cell, warnings above all (EU-Alert, WEA,
//! ETWS), and here and there the name of the area or advertising. Pages of 82 octets, as 3GPP TS 23.041 (9.4.1) puts
//! them together, in the letters of TS 23.038: seven bits of the GSM alphabet or UCS-2. What is written to one phone
//! goes another way and is not read. LTE sends the same pages in its system information (lte_warnings.rs).

use serde::Serialize;

/// One page of a message.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Page {
    /// What the message is about, as a number the standards or the operator gave it (message identifier).
    pub id: u16,
    /// Serial number: another message, or a new version of the same, has another one.
    pub serial: u16,
    /// "alert", "test" (of the alerts) or "info"
    pub kind: &'static str,
    /// ISO 639-1, when the message says.
    pub language: Option<String>,
    pub page: u8,
    pub of: u8,
    pub text: String,
}

/// The message identifiers of warnings (TS 23.041, 9.4.1.2.2).
fn kind(id: u16) -> &'static str {
    match id {
        0x1103 | 0x111C..=0x111E | 0x1129..=0x112B | 0x112E | 0x112F | 0x113B | 0x1146 => "test",
        0x1100..=0x18FF => "alert",
        _ => "info",
    }
}

/// Whether it is for the phone alone: where satellites are, data for the SIM card, the area an alert is for.
fn for_machines(id: u16) -> bool {
    matches!(id, 0x03E8..=0x03EB | 0x1000..=0x10FF | 0x1130)
}

const LANGUAGES: [&str; 21] =
    ["de", "en", "it", "fr", "es", "nl", "sv", "da", "pt", "fi", "no", "el", "tr", "hu", "pl", "", "cs", "he", "ar", "ru", "is"];

/// The GSM alphabet's 128 letters; 0x1B goes to the extension table.
const LETTERS: &str = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞ\u{1b}ÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà";

/// A letter after 0x1B. One that the extension table lacks is the alphabet's own.
fn extended(c: u8, alphabet: &[char]) -> char {
    match c {
        0x0A => '\n',
        0x14 => '^',
        0x28 => '{',
        0x29 => '}',
        0x2F => '\\',
        0x3C => '[',
        0x3D => '~',
        0x3E => ']',
        0x40 => '|',
        0x65 => '€',
        0x1B => ' ',
        _ => alphabet[c as usize],
    }
}

/// Seven-bit letters, the first in the lowest bits.
fn letters(b: &[u8]) -> String {
    let alphabet: Vec<char> = LETTERS.chars().collect();
    let mut out = String::new();
    let mut escape = false;
    for k in 0..b.len() * 8 / 7 {
        let (i, shift) = (k * 7 / 8, k * 7 % 8);
        let two = b[i] as u16 | (b.get(i + 1).copied().unwrap_or(0) as u16) << 8;
        let c = (two >> shift & 0x7F) as u8;
        if std::mem::take(&mut escape) {
            out.push(extended(c, &alphabet));
        } else if c == 0x1B {
            escape = true;
        } else {
            out.push(alphabet[c as usize]);
        }
    }
    out
}

fn ucs2(b: &[u8]) -> String {
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Without the padding (carriage returns, or zeroes) and with plain line ends. None when it is no text.
fn tidy(s: &str) -> Option<String> {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == '\0' || c == '@' && s.ends_with("@@"));
    let odd = s.chars().filter(|&c| c == '\u{fffd}' || (c.is_control() && c != '\n')).count();
    (!s.is_empty() && odd == 0).then(|| s.to_string())
}

/// A page as sent on GSM: serial number, message identifier, coding, page and pages, then up to 82 octets of text.
pub fn page(b: &[u8]) -> Option<Page> {
    let (&[s1, s2, i1, i2, coding, pages], text) = b.split_first_chunk::<6>()?;
    let (page, of) = if pages >> 4 == 0 || pages & 15 == 0 { (1, 1) } else { (pages >> 4, pages & 15) };
    read(u16::from_be_bytes([i1, i2]), u16::from_be_bytes([s1, s2]), coding, page, of, text)
}

/// A page's text, in the letters that `coding` says (TS 23.038, 5).
pub fn read(id: u16, serial: u16, coding: u8, page: u8, of: u8, text: &[u8]) -> Option<Page> {
    if page > of {
        return None;
    }
    let named = |k: usize| LANGUAGES.get(k).filter(|l| !l.is_empty()).map(|l| l.to_string());
    let (language, text) = match coding {
        0x00..=0x0F => (named(coding as usize), letters(text)),
        // the language's two letters and a carriage return come first
        0x10 => {
            let all = letters(text);
            let (head, rest) = (all.chars().take(2).collect::<String>(), all.chars().skip(3).collect());
            (Some(head), rest)
        }
        0x11 => (Some(letters(text.get(..2)?)), ucs2(&text[2..])),
        0x20..=0x2F => (named(coding as usize - 16), letters(text)),
        // the general coding, not compressed: seven bits or UCS-2
        _ if coding & 0xEC == 0x40 || coding & 0xF4 == 0xF0 => (None, letters(text)),
        _ if coding & 0xEC == 0x48 => (None, ucs2(text)),
        // codings with no meaning yet are to be taken for seven bits
        0x12..=0x1F | 0x30..=0x3F | 0x80..=0x8F | 0xA0..=0xCF => (None, letters(text)),
        _ => return None,
    };
    let language = language.filter(|l| l.len() == 2 && l.bytes().all(|c| c.is_ascii_lowercase()));
    if for_machines(id) {
        return None;
    }
    Some(Page { id, serial, kind: kind(id), language, page, of, text: tidy(&text)? })
}

/// A warning with no text of its own: an earthquake's or a tsunami's, which the identifier tells.
pub fn wordless(id: u16, serial: u16) -> Page {
    Page { id, serial, kind: kind(id), language: None, page: 1, of: 1, text: String::new() }
}

/// A page of seven-bit text, filled up with carriage returns.
pub(crate) fn synth(id: u16, serial: u16, coding: u8, pages: u8, text: &str) -> [u8; 88] {
    let mut out = [0u8; 88];
    out[..2].copy_from_slice(&serial.to_be_bytes());
    out[2..4].copy_from_slice(&id.to_be_bytes());
    (out[4], out[5]) = (coding, pages);
    let codes = text.chars().map(|c| LETTERS.chars().position(|l| l == c).expect("a letter of the alphabet"));
    for (k, c) in codes.chain(std::iter::repeat(0x0D)).take(93).enumerate() {
        let (i, shift) = (6 + k * 7 / 8, k * 7 % 8);
        let two = (c as u16) << shift;
        out[i] |= two as u8;
        if i + 1 < 88 {
            out[i + 1] |= (two >> 8) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_of_seven_bits() {
        assert_eq!(LETTERS.chars().count(), 128);
        // the example every description of the packing uses
        assert_eq!(letters(&[0xE8, 0x32, 0x9B, 0xFD, 0x46, 0x97, 0xD9, 0xEC, 0x37]), "hellohello");
        // the euro sign, two letters long
        assert_eq!(letters(&[0x9B, 0x32]), "€");
        // one the extension table lacks (0x1B, then A) is the alphabet's
        assert_eq!(letters(&[0x9B, 0x20]), "A");
    }

    #[test]
    fn pages_in_each_coding() {
        let p = page(&synth(4370, 0x4001, 0x01, 0x12, "TEST. Take shelter")).unwrap();
        assert_eq!((p.kind, p.language.as_deref(), p.page, p.of, p.text.as_str()), ("alert", Some("en"), 1, 2, "TEST. Take shelter"));
        let p = page(&synth(50, 1, 0x10, 0x11, "pl\rStrefa 7")).unwrap();
        assert_eq!((p.kind, p.language.as_deref(), p.text.as_str()), ("info", Some("pl"), "Strefa 7"));
        let mut wide = vec![0x40, 0x10, 0x11, 0x1C, 0x48, 0x11];
        wide.extend("Próba syren".encode_utf16().flat_map(u16::to_be_bytes));
        wide.resize(88, 0);
        let p = page(&wide).unwrap();
        assert_eq!((p.kind, p.language, p.text.as_str()), ("test", None, "Próba syren"));
        // the same with its language in front: "pl" in seven bits
        let marked = [&wide[..4], &[0x11, 0x11, 0x70, 0x36], &wide[6..86]].concat();
        let p = page(&marked).unwrap();
        assert_eq!((p.language.as_deref(), p.text.as_str()), (Some("pl"), "Próba syren"));
        // Icelandic, and codings nobody has given a meaning yet
        assert_eq!(page(&synth(50, 1, 0x24, 0x11, "Hekla")).unwrap().language.as_deref(), Some("is"));
        for coding in [0x13, 0x35, 0x81, 0xC0] {
            assert_eq!(page(&synth(50, 1, coding, 0x11, "Hekla")).unwrap().text, "Hekla", "{coding:02X}");
        }
        // the assistance data of positioning, a SIM card's, and the area of an alert
        for id in [0x03E8, 0x1080, 0x1130] {
            assert_eq!(page(&synth(id, 1, 0x01, 0x11, "Hekla")), None, "{id:04X}");
        }
        // eight-bit data, a third page of two, nothing but padding
        assert_eq!(page(&synth(50, 1, 0x44, 0x11, "data")), None);
        assert_eq!(page(&synth(50, 1, 0x01, 0x32, "page")), None);
        assert_eq!(page(&synth(50, 1, 0x01, 0x11, "")), None);
    }
}
