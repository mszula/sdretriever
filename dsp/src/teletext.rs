//! Teletext of a television programme (ETSI EN 300 706, in DVB as EN 300 472 packs it): pages of 25 rows of 40
//! characters, sent over and over by number, some of them the programme's subtitles. Read to presentation level 1.5: text
//! in the alphabets of Europe, block mosaics, colours, tall and wide characters, the accented letters and signs that
//! packets 26 put over the page, and the four coloured links of its last row. Finer colours, redefined characters and the
//! smoothed mosaics of later levels are left out, and so is Arabic.
//!
//! Whoever draws a page gets `CELLS` words, one a character, see `cell`.

use std::collections::{BTreeMap, BTreeSet};

use crate::tv::Pes;

pub const COLS: usize = 40;
pub const ROWS: usize = 25;
pub const CELLS: usize = COLS * ROWS;

/// A cell's word: the character in the low 21 bits, three bits of its colour, three of the background's (1 red, 2 green,
/// 4 blue), then these.
pub mod cell {
    pub const FG: u32 = 21;
    pub const BG: u32 = 24;
    pub const FLASH: u32 = 1 << 27;
    /// To be shown when the viewer asks for it: the answer of a quiz.
    pub const CONCEALED: u32 = 1 << 28;
    /// The television picture shows here.
    pub const CLEAR: u32 = 1 << 29;
    /// Drawn over the cell below too.
    pub const TALL: u32 = 1 << 30;
    /// Drawn over the next cell too.
    pub const WIDE: u32 = 1 << 31;
    /// Block mosaics are characters of Unicode's private use area from here: six bits for the blocks, left to right and
    /// top to bottom from the lowest, and one for blocks with a gap between them.
    pub const MOSAIC: u32 = 0xE000;
    pub const SEPARATED: u32 = 0x40;
}

const SPACE: u8 = 0x20;

/// The four data bits of a byte in Hamming 8/4 code, one wrong bit put right.
fn hamming8(b: u8) -> Option<u8> {
    (0..16).find(|&d| (coded8(d) ^ b).count_ones() < 2)
}

fn coded8(d: u8) -> u8 {
    let [a, b, c, e] = [d & 1, d >> 1 & 1, d >> 2 & 1, d >> 3 & 1];
    let (p1, p2, p3) = (1 ^ a ^ c ^ e, 1 ^ a ^ b ^ e, 1 ^ a ^ b ^ c);
    p1 | a << 1 | p2 << 2 | b << 3 | p3 << 4 | c << 5 | (p1 ^ p2 ^ p3 ^ a ^ b ^ c ^ e ^ 1) << 6 | e << 7
}

/// The places of the 18 data bits in a triplet of Hamming 24/18, counted from 1; the others are parity.
fn data_places() -> impl Iterator<Item = u32> {
    (1..24).filter(|p: &u32| !p.is_power_of_two())
}

/// Exclusive or of the places of the bits that are set, 31 in a triplet with no error.
fn places(v: u32) -> u32 {
    (1..24).filter(|p| v >> (p - 1) & 1 != 0).fold(0, |s, p| s ^ p)
}

/// The 18 data bits of three bytes in Hamming 24/18 code, one wrong bit put right.
fn hamming24(b: &[u8]) -> Option<u32> {
    let mut v = b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16;
    let wrong = places(v) ^ 31;
    if v.count_ones() & 1 == 0 {
        match wrong {
            0 => {} // the last bit, the parity of all
            1..=23 => v ^= 1 << (wrong - 1),
            _ => return None,
        }
    } else if wrong != 0 {
        return None;
    }
    Some(data_places().enumerate().fold(0, |d, (i, p)| d | (v >> (p - 1) & 1) << i))
}

/// A character with odd parity.
fn odd(b: u8) -> Option<u8> {
    (b.count_ones() & 1 == 1).then_some(b & 0x7F)
}

/// Alphabets that take the place of ASCII.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Alphabet {
    /// With the thirteen letters of a national option (`NATIONAL`).
    Latin(Option<usize>),
    Cyrillic(usize),
    Greek,
    Hebrew,
}

/// Where a national option has its thirteen characters (table 36).
const NATIONAL_AT: [u8; 13] = [0x23, 0x24, 0x40, 0x5B, 0x5C, 0x5D, 0x5E, 0x5F, 0x60, 0x7B, 0x7C, 0x7D, 0x7E];
const CZECH: usize = 0;
const ENGLISH: usize = 1;
const ESTONIAN: usize = 2;
const FRENCH: usize = 3;
const GERMAN: usize = 4;
const ITALIAN: usize = 5;
const LETTISH: usize = 6;
const POLISH: usize = 7;
const PORTUGUESE: usize = 8;
const RUMANIAN: usize = 9;
const SERBIAN: usize = 10;
const SWEDISH: usize = 11;
const TURKISH: usize = 12;
const NATIONAL: [&str; 13] = [
    "#ůčťžýířéáěúš", "£$@←½→↑#—¼‖¾÷", "#õŠÄÖŽÜÕšäöžü", "éïàëêùî#èâôûç", "#$§ÄÖÜ^_°äöüß", "£$é°ç→↑#ùàòèì",
    "#$ŠėęŽčūšąųžį", "#ńąŻŚŁćóężśłź", "ç$¡áéíóú¿üñèà", "#¤ŢÂŞĂÎıţâşăî", "#ËČĆŽĐŠëčćžđš", "#¤ÉÄÖÅÜ_éäöåü",
    "₺ğİŞÖÇÜĞışöçü",
];

/// Capitals from 4/0 to 5/F and small letters from 6/0 to 7/E.
const CYRILLIC: [[&str; 2]; 3] = [
    ["ЧАБЦДЕФГХИЈКЛМНОПЌРСТУВЃЉЊЗЋЖЂШЏ", "чабцдефгхијклмнопќрстувѓљњзћжђш"],
    ["ЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЪЗШЭЩЧЫ", "юабцдефгхийклмнопярстужвьъзшэщч"],
    ["ЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬІЗШЄЩЧЇ", "юабцдефгхийклмнопярстужвьізшєщч"],
];
const GREEK: [&str; 2] = ["ΐΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡʹΣΤΥΦΧΨΩΪΫάέήί", "ΰαβγδεζηθικλμνξοπρςστυφχψωϊϋόύώ"];
/// From 5/B: signs, then letters.
const HEBREW: &str = "←½→↑#אבגדהוזחטיךכלםמןנסעףפץצקרשת₪‖¾÷";

fn nth(s: &str, i: usize) -> char {
    s.chars().nth(i).unwrap_or(' ')
}

impl Alphabet {
    /// The alphabets and options of table 32 by seven bits: four for the region, three that a page's header has too.
    fn of(designation: u8) -> Alphabet {
        let latin = |options: [usize; 8]| Alphabet::Latin(options.get(designation as usize & 7).copied().filter(|&o| o < NATIONAL.len()));
        const NONE: usize = usize::MAX;
        match (designation >> 3, designation & 7) {
            (1, _) => latin([POLISH, GERMAN, SWEDISH, ITALIAN, FRENCH, NONE, CZECH, NONE]),
            (2, _) => latin([ENGLISH, GERMAN, SWEDISH, ITALIAN, FRENCH, PORTUGUESE, TURKISH, NONE]),
            (3, _) => latin([NONE, NONE, NONE, NONE, NONE, SERBIAN, NONE, RUMANIAN]),
            (4, 0) => Alphabet::Cyrillic(0),
            (4, 4) => Alphabet::Cyrillic(1),
            (4, 5) => Alphabet::Cyrillic(2),
            (4, _) => latin([NONE, GERMAN, ESTONIAN, LETTISH, NONE, NONE, CZECH, NONE]),
            (6, 7) => Alphabet::Greek,
            (6, _) => latin([NONE, NONE, NONE, NONE, NONE, NONE, TURKISH, NONE]),
            (10, 5) => Alphabet::Hebrew,
            _ => latin([ENGLISH, GERMAN, SWEDISH, ITALIAN, FRENCH, PORTUGUESE, CZECH, NONE]),
        }
    }

    /// The character of a code from 0x20 to 0x7F.
    fn char(self, code: u8) -> char {
        let letters = |set: &[&str; 2]| match code {
            0x7F => '■',
            0x60.. => nth(set[1], code as usize - 0x60),
            _ => nth(set[0], code as usize - 0x40),
        };
        match self {
            _ if code == 0x7F => '■',
            Alphabet::Latin(Some(n)) => match NATIONAL_AT.iter().position(|&a| a == code) {
                Some(i) => nth(NATIONAL[n], i),
                None => code as char,
            },
            Alphabet::Cyrillic(n) => match code {
                0x40.. => letters(&CYRILLIC[n]),
                0x26 => ['&', 'ы', 'ї'][n],
                _ => code as char,
            },
            Alphabet::Greek => match code {
                0x40.. => letters(&GREEK),
                0x3C => '«',
                0x3E => '»',
                _ => code as char,
            },
            Alphabet::Hebrew => match code {
                0x5B.. => nth(HEBREW, code as usize - 0x5B),
                0x23 => '£',
                _ => code as char,
            },
            Alphabet::Latin(None) => code as char,
        }
    }
}

/// The region of table 32 whose options the pages of a programme in this language use, unless they say so themselves: by
/// practice, not by the standard.
fn region(language: &str) -> u8 {
    match language {
        "pol" => 1,
        "tur" => 2,
        "srp" | "scc" | "hrv" | "scr" | "slv" | "bos" | "rum" | "ron" => 3,
        "rus" | "bul" | "ukr" | "est" | "lav" | "lit" | "mac" | "mkd" | "bel" => 4,
        "gre" | "ell" => 6,
        "heb" => 10,
        _ => 0,
    }
}

/// Signs that packets 26 add (the G2 set, table 37) from 2/0, but for the accents of its fifth column.
const SIGNS: [&str; 5] = [" ¡¢£$¥#§¤‘“«←↑→↓", "°±²³×µ¶·÷’”»¼½¾¿", "―¹®©™♪₠‰α   ⅛⅜⅝⅞", "ΩÆĐªĦ ĲĿŁØŒºÞŦŊŉ", "ĸæđðħıĳŀłøœßþŧŋ■"];
/// And with a Cyrillic alphabet, which has these from 6/0.
const LATIN_BY_CYRILLIC: &str = "DEFGIJKLNQRSUVWZdefgijklnqrsuvwz";

fn sign(code: u8, alphabet: Alphabet) -> Option<char> {
    let c = match (code, alphabet) {
        (0x60.., Alphabet::Cyrillic(_)) => nth(LATIN_BY_CYRILLIC, code as usize - 0x60),
        (0x59, Alphabet::Cyrillic(_)) => 'Ł',
        (0x5A, Alphabet::Cyrillic(_)) => 'ł',
        (0x5B, Alphabet::Cyrillic(_)) => 'ß',
        (0x20..=0x3F, _) => nth(SIGNS[(code >> 4) as usize - 2], code as usize & 15),
        (0x50.., _) => nth(SIGNS[(code >> 4) as usize - 3], code as usize & 15),
        _ => return None,
    };
    Some(c).filter(|&c| c != ' ' || code == 0x20)
}

/// Letters with each of the accents from 4/1 to 4/F, each after the letter it is made of.
const ACCENTED: [&str; 15] = [
    "AÀEÈIÌNǸOÒUÙWẀYỲaàeèiìnǹoòuùwẁyỳ",
    "AÁCĆEÉGǴIÍLĹNŃOÓRŔSŚUÚWẂYÝZŹaácćeégǵiílĺnńoórŕsśuúwẃyýzź",
    "AÂCĈEÊGĜHĤIÎJĴOÔSŜUÛWŴYŶaâcĉeêgĝhĥiîjĵoôsŝuûwŵyŷ",
    "AÃIĨNÑOÕUŨaãiĩnñoõuũ",
    "AĀEĒIĪOŌUŪaāeēiīoōuū",
    "AĂEĔGĞIĬOŎUŬaăeĕgğiĭoŏuŭ",
    "CĊEĖGĠIİZŻcċeėgġzż",
    "AÄEËIÏOÖUÜWẄYŸaäeëiïoöuüwẅyÿ",
    "",
    "AÅUŮaåuů",
    "CÇGĢKĶLĻNŅRŖSŞTŢcçgģkķlļnņrŗsştţ",
    "",
    "OŐUŰoőuű",
    "AĄEĘIĮUŲaąeęiįuų",
    "CČDĎEĚLĽNŇRŘSŠTŤZŽcčdďeělľnňrřsštťzž",
];

fn accented(letter: char, accent: u8) -> char {
    let mut pairs = ACCENTED[accent as usize - 1].chars();
    while let (Some(plain), Some(with)) = (pairs.next(), pairs.next()) {
        if plain == letter {
            return with;
        }
    }
    letter
}

/// Links to other pages: red, green, yellow, cyan, one that nobody shows, and the index.
pub const LINKS: usize = 6;

/// A page as it came.
#[derive(Clone)]
struct Page {
    sub: u16,
    rows: [[u8; COLS]; ROWS],
    /// The three bits of its header for the letters of a language, and all seven where a packet 28 names them.
    national: u8,
    designation: Option<u8>,
    second: Option<u8>,
    /// Shown over the picture: a newsflash or subtitles.
    boxed: bool,
    subtitle: bool,
    no_header: bool,
    no_rows: bool,
    /// Packets 26 by their number: characters over the page.
    over: BTreeMap<u8, [Option<u32>; 13]>,
    links: [Option<u16>; LINKS],
    /// When it is to be shown, in µs of the programme's clock.
    at: Option<i64>,
}

/// A page to draw.
pub struct Shown {
    /// 100 to 899.
    pub number: u16,
    /// Which of the pages that take turns under this number.
    pub sub: u16,
    pub at: Option<i64>,
    /// To be shown over the picture, and only where it isn't `cell::CLEAR`.
    pub boxed: bool,
    pub links: [Option<u16>; LINKS],
    pub cells: Vec<u32>,
}

/// 0x1F4 is page 1F4, which holds data for receivers; people get those whose digits are decimal.
fn decimal(number: u16) -> Option<u16> {
    let d = [number >> 8, number >> 4 & 15, number & 15];
    (d.iter().all(|&d| d < 10) && (1..9).contains(&d[0])).then(|| d[0] * 100 + d[1] * 10 + d[2])
}

/// What packets 28 and 29 say of the alphabets.
#[derive(Clone, Copy, Default)]
struct Letters {
    first: Option<u8>,
    second: Option<u8>,
}

fn letters(data: &[u8]) -> Option<Letters> {
    if hamming8(data[0])? != 0 {
        return None;
    }
    let (a, b) = (hamming24(&data[1..4])?, hamming24(&data[4..7])?);
    // anything but a page of text means something else by these bits
    (a & 0x7F == 0).then(|| {
        let second = (a >> 14 & 15 | (b & 7) << 4) as u8;
        Letters { first: Some((a >> 7 & 0x7F) as u8), second: Some(second).filter(|&s| s != 0x7F) }
    })
}

/// The teletext of one programme.
pub struct Teletext {
    pub pid: u16,
    pes: Pes,
    region: u8,
    /// By number, as hexadecimal digits.
    pages: BTreeMap<u16, Page>,
    /// The page each magazine is sending.
    open: [Option<u16>; 8],
    magazines: [Letters; 8],
    changed: BTreeSet<u16>,
}

impl Teletext {
    /// `language`: ISO 639-2, as the programme's tables give it.
    pub fn new(pid: u16, language: &str) -> Teletext {
        Teletext { pid, pes: Pes::default(), region: region(language), pages: BTreeMap::new(), open: [None; 8], magazines: Default::default(), changed: BTreeSet::new() }
    }

    /// TS packets of the multiplex; `now`: about where the programme is, in µs of its clock.
    pub fn push(&mut self, packets: &[u8], now: Option<i64>) {
        for p in crate::tv::pes_of(&mut self.pes, self.pid, packets) {
            let at = p.pts.map(|t| crate::tv::us_near(t, now)).or(now);
            // the data identifiers of EBU teletext, then units of one line each
            if !p.data.first().is_some_and(|id| (0x10..=0x1F).contains(id)) {
                continue;
            }
            let mut b = &p.data[1..];
            while let [id, len, rest @ ..] = b {
                let Some(unit) = rest.get(..*len as usize) else { break };
                if matches!(id, 0x02 | 0x03) && unit.len() == 44 && unit[1] == 0xE4 {
                    let line: Vec<u8> = unit[2..].iter().map(|b| b.reverse_bits()).collect();
                    self.line(&line, at);
                }
                b = &rest[*len as usize..];
            }
        }
    }

    /// One packet of teletext, from its address on.
    fn line(&mut self, b: &[u8], at: Option<i64>) -> Option<()> {
        let (low, high) = (hamming8(b[0])?, hamming8(b[1])?);
        let (magazine, row) = ((low & 7) as usize, low >> 3 | high << 1);
        let data = &b[2..];
        if row == 0 {
            return self.header(magazine, data, at);
        }
        if row == 29 {
            self.magazines[magazine] = letters(data)?;
            return Some(());
        }
        let number = self.open[magazine]?;
        let page = self.pages.get_mut(&number)?;
        match row {
            1..=24 => {
                for (had, came) in page.rows[row as usize].iter_mut().zip(data) {
                    // an error leaves what came before
                    if let Some(c) = odd(*came) {
                        *had = c;
                    }
                }
            }
            26 => {
                let triplets = std::array::from_fn(|i| hamming24(&data[1 + 3 * i..]));
                page.over.insert(hamming8(data[0])?, triplets);
            }
            27 if hamming8(data[0])? == 0 => {
                for (i, link) in page.links.iter_mut().enumerate() {
                    let n: Vec<u8> = data[1 + 6 * i..][..6].iter().map(|&b| hamming8(b)).collect::<Option<_>>()?;
                    // the magazine is told by the bits in which it differs from this one
                    let m = magazine as u8 ^ (n[3] >> 3 | n[5] >> 1 & 6);
                    *link = decimal((if m == 0 { 8 } else { m } as u16) << 8 | (n[1] as u16) << 4 | n[0] as u16);
                }
            }
            28 => {
                let l = letters(data)?;
                (page.designation, page.second) = (l.first, l.second);
            }
            _ => return None,
        }
        self.changed.insert(number);
        Some(())
    }

    fn header(&mut self, magazine: usize, data: &[u8], at: Option<i64>) -> Option<()> {
        // with an error here the rows that follow belong nobody knows where
        self.open[magazine] = None;
        let mut n = [0; 8];
        for (n, &b) in n.iter_mut().zip(data) {
            *n = hamming8(b)?;
        }
        // where pages come one after another, one's beginning ends any other's
        if n[7] & 1 != 0 {
            self.open = [None; 8];
        }
        let number = (if magazine == 0 { 8 } else { magazine as u16 }) << 8 | (n[1] as u16) << 4 | n[0] as u16;
        decimal(number)?;
        self.open[magazine] = Some(number);
        let sub = n[2] as u16 | (n[3] as u16 & 7) << 4 | (n[4] as u16) << 8 | (n[5] as u16 & 3) << 12;
        let erase = n[3] & 8 != 0;
        if erase || self.pages.get(&number).is_none_or(|p| p.sub != sub) {
            self.pages.remove(&number);
        }
        let page = self.pages.entry(number).or_insert_with(|| Page {
            sub, rows: [[SPACE; COLS]; ROWS], national: 0, designation: None, second: None, boxed: false, subtitle: false, no_header: false, no_rows: false,
            over: BTreeMap::new(), links: [None; LINKS], at: None,
        });
        page.at = at;
        page.national = n[7] >> 3 | n[7] >> 1 & 2 | (n[7] & 2) << 1;
        page.subtitle = n[5] & 8 != 0;
        page.boxed = n[5] & 12 != 0;
        page.no_header = n[6] & 1 != 0;
        page.no_rows = n[6] & 8 != 0;
        for (had, &came) in page.rows[0][8..].iter_mut().zip(&data[8..]) {
            if let Some(c) = odd(came) {
                *had = c;
            }
        }
        for (i, digit) in [number >> 8, number >> 4 & 15, number & 15].into_iter().enumerate() {
            page.rows[0][i + 2] = b'0' + digit as u8;
        }
        self.changed.insert(number);
        Some(())
    }

    /// The pages that came or changed since the last call.
    pub fn take(&mut self) -> Vec<Shown> {
        let changed = std::mem::take(&mut self.changed);
        changed.into_iter().filter_map(|n| self.draw(n)).collect()
    }

    fn draw(&self, number: u16) -> Option<Shown> {
        let page = self.pages.get(&number)?;
        let magazine = self.magazines[(number >> 8 & 7) as usize];
        let local = self.region << 3 | page.national;
        // a magazine's packet has the options that most of its pages use: the page's own header knows better
        let first = page.designation.or(magazine.first.map(|d| d & 0x78 | page.national)).unwrap_or(local);
        let second = page.second.or(magazine.second);
        let (alphabet, second) = (Alphabet::of(first), second.map(Alphabet::of));
        let mut cells = Vec::with_capacity(CELLS);
        let mut under: Option<Vec<u32>> = None;
        for (r, row) in page.rows.iter().enumerate() {
            let hidden = if r == 0 { page.no_header } else { page.no_rows };
            let (line, tall) = match under.take() {
                // below tall letters nothing is shown but the lower half of them
                Some(line) => (line, false),
                None if hidden => (blank(page.boxed), false),
                None => draw_row(row, alphabet, second, page.boxed),
            };
            if tall && r + 1 < ROWS {
                under = Some(line.iter().map(|c| c & (7 << cell::BG | cell::CLEAR) | SPACE as u32).collect());
            }
            cells.extend(line);
        }
        draw_over(&mut cells, page, alphabet);
        Some(Shown { number: decimal(number)?, sub: page.sub, at: page.at, boxed: page.boxed, links: page.links, cells })
    }
}

fn blank(clear: bool) -> Vec<u32> {
    vec![SPACE as u32 | 7 << cell::FG | if clear { cell::CLEAR } else { 0 }; COLS]
}

/// A row of codes as cells, and whether some of it is tall (clause 12.2).
fn draw_row(row: &[u8; COLS], first: Alphabet, second: Option<Alphabet>, boxed: bool) -> (Vec<u32>, bool) {
    let (mut fg, mut bg, mut alphabet) = (7u32, 0u32, first);
    let (mut mosaic, mut separated, mut hold, mut flash, mut concealed, mut inside) = (false, false, false, false, false, false);
    let (mut size, mut held, mut skip, mut any_tall) = (0u32, SPACE as u32, false, false);
    let mut out = Vec::with_capacity(COLS);
    for (i, &code) in row.iter().enumerate() {
        // what holds from this place on
        match code {
            0x09 => flash = false,
            0x0C => {
                if size != 0 {
                    held = SPACE as u32;
                }
                size = 0;
            }
            0x18 => concealed = true,
            0x19 => separated = false,
            0x1A => separated = true,
            0x1C => bg = 0,
            0x1D => bg = fg,
            0x1E => hold = true,
            _ => {}
        }
        let char = match code {
            0..0x20 if hold && mosaic => held,
            0..0x20 => SPACE as u32,
            _ if mosaic && code & 0x20 != 0 => {
                held = cell::MOSAIC | (code & 0x1F | code >> 1 & 0x20) as u32 | if separated { cell::SEPARATED } else { 0 };
                held
            }
            _ => alphabet.char(code) as u32,
        };
        let clear = boxed && !inside;
        let second_half = std::mem::take(&mut skip);
        let mut word = if clear || second_half { SPACE as u32 } else { char | size };
        skip = word & cell::WIDE != 0;
        any_tall |= word & cell::TALL != 0;
        word |= fg << cell::FG | bg << cell::BG;
        word |= if flash { cell::FLASH } else { 0 } | if concealed { cell::CONCEALED } else { 0 } | if clear { cell::CLEAR } else { 0 };
        out.push(word);
        // and what holds after it
        match code {
            0..=7 | 0x10..=0x17 => {
                fg = (code & 7) as u32;
                concealed = false;
                if mosaic != (code & 0x10 != 0) {
                    mosaic = !mosaic;
                    held = SPACE as u32;
                }
            }
            0x08 => flash = true,
            0x0A => inside = false,
            // sent twice, so that an error doesn't open a hole in the picture
            0x0B => inside |= row.get(i + 1) == Some(&0x0B),
            0x0D..=0x0F => {
                let new = [cell::TALL, cell::WIDE, cell::TALL | cell::WIDE][code as usize - 0x0D];
                if size != new {
                    held = SPACE as u32;
                }
                size = new;
            }
            0x1B => {
                if let Some(second) = second {
                    alphabet = if alphabet == first { second } else { first };
                }
            }
            0x1F => hold = false,
            _ => {}
        }
    }
    (out, any_tall)
}

/// Packets 26: characters put over what the page has in their place (clause 12.3).
fn draw_over(cells: &mut [u32], page: &Page, alphabet: Alphabet) {
    let plain = if let Alphabet::Latin(_) = alphabet { Alphabet::Latin(None) } else { alphabet };
    let mut row = 0;
    let in_order = page.over.iter().enumerate().take_while(|(i, (n, _))| *i == **n as usize);
    for t in in_order.flat_map(|(_, (_, set))| set) {
        // a triplet lost may have been the one that said which row the next ones are on
        let Some(t) = t else { return };
        let (address, mode, data) = ((t & 63) as usize, t >> 6 & 31, (t >> 11) as u8);
        let char = match (address, mode) {
            (40.., 0x1F) => return,
            (63, 0x07) => {
                row = 0;
                continue;
            }
            (40.., 0x01 | 0x04) => {
                row = if address == 40 { 24 } else { address - 40 };
                continue;
            }
            (40.., _) => continue,
            (_, 0x0F) if data >= SPACE => sign(data, alphabet),
            (_, 0x10) if data == 0x2A => Some('@'),
            (_, 0x10..) if data >= SPACE => match plain.char(data) {
                c if mode == 0x10 => Some(c),
                c => Some(accented(c, mode as u8 - 0x10)),
            },
            _ => None,
        };
        let cell = &mut cells[row * COLS + address];
        if let (Some(c), 0) = (char, *cell & cell::CLEAR) {
            *cell = *cell & !0x1F_FFFF | c as u32;
        }
    }
}

/// Teletext made up, for tests and the demo.
pub mod synth {
    use super::*;

    /// A page to send. Its rows are text with the control codes among it as they are ("\x03Weather").
    #[derive(Clone, Default)]
    pub struct Page {
        pub number: u16,
        pub sub: u16,
        /// The header's three bits for the language's letters, and the region they are of.
        pub national: u8,
        pub region: u8,
        pub subtitle: bool,
        /// Pages of all magazines come one after another, instead of each magazine's on their own.
        pub serial: bool,
        /// Up to 32 characters.
        pub header: String,
        pub rows: Vec<(u8, String)>,
        /// Red, green, yellow, cyan.
        pub links: Vec<u16>,
    }

    pub fn triplet(d: u32) -> [u8; 3] {
        let mut v = data_places().enumerate().fold(0, |v, (i, p)| v | (d >> i & 1) << (p - 1));
        let wrong = places(v) ^ 31;
        for i in 0..5 {
            v |= (wrong >> i & 1) << ((1 << i) - 1);
        }
        v |= (1 ^ v.count_ones() & 1) << 23;
        [v as u8, (v >> 8) as u8, (v >> 16) as u8]
    }

    fn parity(c: u8) -> u8 {
        c | ((c.count_ones() & 1 == 0) as u8) << 7
    }

    /// The code of a character, and what a packet 26 adds where the alphabet lacks it: a mode and its data.
    fn code(c: char, alphabet: Alphabet) -> (u8, Option<(u32, u8)>) {
        // a control code, or the block with all its parts
        if (c as u32) < 0x20 || c == '\x7F' {
            return (c as u8, None);
        }
        // blocks as `cell` counts them
        if let Some(b) = (c as u32).checked_sub(super::cell::MOSAIC).filter(|b| *b < 64) {
            return (0x20 | (b & 0x1F | (b & 0x20) << 1) as u8, None);
        }
        if let Some(code) = (0x20..0x80).find(|&b| alphabet.char(b) == c) {
            return (code, None);
        }
        for (i, pairs) in ACCENTED.iter().enumerate() {
            let pairs: Vec<char> = pairs.chars().collect();
            if let Some(p) = pairs.chunks(2).find(|p| p[1] == c) {
                return (p[0] as u8, Some((0x11 + i as u32, p[0] as u8)));
            }
        }
        match (0x21..0x80).find(|&b| sign(b, alphabet) == Some(c)) {
            Some(b) => (b' ', Some((0x0F, b))),
            None => (b'?', None),
        }
    }

    fn line(magazine: u8, row: u8, data: &[u8]) -> Vec<u8> {
        assert_eq!(data.len(), 40);
        [&[coded8(magazine & 7 | (row & 1) << 3), coded8(row >> 1)], data].concat()
    }

    /// The lines of a page, from its header on.
    pub fn lines(p: &Page) -> Vec<Vec<u8>> {
        let magazine = (p.number / 100) as u8;
        let digits = |n: u16| [(n % 10) as u8, (n / 10 % 10) as u8];
        let alphabet = Alphabet::of(p.region << 3 | p.national);
        let [units, tens] = digits(p.number);
        let national = (p.national & 1) << 3 | (p.national & 2) << 1 | (p.national & 4) >> 1;
        let nibbles = [
            units, tens, p.sub as u8 & 15, (p.sub >> 4) as u8 & 7 | 8, (p.sub >> 8) as u8 & 15, (p.sub >> 12) as u8 & 3 | (p.subtitle as u8) << 3,
            p.subtitle as u8, national | p.serial as u8,
        ];
        let mut head: Vec<u8> = nibbles.iter().map(|&n| coded8(n)).collect();
        let text = format!("{:<32}", p.header);
        head.extend(text.chars().take(32).map(|c| parity(code(c, alphabet).0)));
        let mut out = vec![line(magazine, 0, &head)];
        let mut over = Vec::new();
        let mut rows = Vec::new();
        for (row, text) in &p.rows {
            let mut data = [parity(SPACE); COLS];
            let mut place = Some(if *row == 24 { 40 } else { *row as u32 + 40 });
            assert!(text.chars().count() <= COLS, "{text}");
            for (i, c) in text.chars().enumerate() {
                let (code, extra) = code(c, alphabet);
                data[i] = parity(code);
                if let Some((mode, d)) = extra {
                    if let Some(row) = place.take() {
                        over.push(row | 0x04 << 6);
                    }
                    over.push(i as u32 | mode << 6 | (d as u32) << 11);
                }
            }
            rows.push(line(magazine, *row, &data));
        }
        if !over.is_empty() {
            let end = 63 | 0x1F << 6 | 0x7F << 11;
            over.resize(over.len().next_multiple_of(13), end);
            for (i, set) in over.chunks(13).enumerate() {
                let data: Vec<u8> = [coded8(i as u8)].into_iter().chain(set.iter().flat_map(|&t| triplet(t))).collect();
                out.push(line(magazine, 26, &data));
            }
        }
        if !p.links.is_empty() {
            let mut data = vec![coded8(0)];
            for i in 0..LINKS {
                let link = p.links.get(i).map_or([15, 15, 15, 7, 15, 3], |&n| {
                    let m = magazine ^ (n / 100) as u8;
                    let [units, tens] = digits(n);
                    [units, tens, 15, 7 | (m & 1) << 3, 15, 3 | (m & 6) << 1]
                });
                data.extend(link.map(coded8));
            }
            data.extend([coded8(15), 0, 0]);
            out.push(line(magazine, 27, &data));
        }
        out.extend(rows);
        out
    }

    /// Lines as the contents of a PES packet whose TS packets come out full (EN 300 472, clause 4.2).
    pub fn data(lines: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0x10];
        let unit = |out: &mut Vec<u8>, id: u8, bytes: &[u8]| {
            out.extend([id, 0x2C, 0xC0, if id == 0xFF { 0xFF } else { 0xE4 }]);
            out.extend(bytes.iter().map(|b| b.reverse_bits()));
        };
        for l in lines {
            unit(&mut out, 0x02, l);
        }
        while (out.len() - 1) / 46 % 4 != 3 {
            unit(&mut out, 0xFF, &[0xFF; 42]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tv::synth::{audio_pes, packetize};

    /// Sent and received, a few lines a PES packet as the lines of a field are.
    fn receive(t: &mut Teletext, pages: &[synth::Page], at: u64) -> Vec<Shown> {
        let lines: Vec<Vec<u8>> = pages.iter().flat_map(synth::lines).collect();
        let mut cc = 0;
        for some in lines.chunks(16) {
            t.push(&packetize(t.pid, &audio_pes(at, &synth::data(some)), &mut cc), None);
        }
        // the packet that tells the last one is over
        t.push(&packetize(t.pid, &audio_pes(at, &synth::data(&[])), &mut cc), None);
        t.take()
    }

    fn text(p: &Shown, row: usize) -> String {
        p.cells[row * COLS..][..COLS].iter().map(|c| char::from_u32(c & 0x1F_FFFF).unwrap()).collect::<String>().trim_end().to_string()
    }

    fn page(number: u16, rows: &[(u8, &str)]) -> synth::Page {
        synth::Page { number, header: "Demo".into(), rows: rows.iter().map(|(r, t)| (*r, t.to_string())).collect(), ..Default::default() }
    }

    #[test]
    fn codes_put_one_error_right_and_see_two() {
        assert_eq!([0, 1, 7, 8, 15].map(coded8), [0x15, 0x02, 0x2F, 0xD0, 0xEA]);
        for d in 0..16 {
            for i in 0..8 {
                assert_eq!(hamming8(coded8(d) ^ 1 << i), Some(d));
                assert_eq!(hamming8(coded8(d) ^ 1 << i ^ 1 << ((i + 3) % 8)), None);
            }
        }
        for d in [0, 0x3FFFF, 0x2A5C3, 0x10001] {
            let sent = synth::triplet(d);
            assert_eq!(hamming24(&sent), Some(d));
            for i in 0..24 {
                let mut e = sent;
                e[i / 8] ^= 1 << (i % 8);
                assert_eq!(hamming24(&e), Some(d), "bit {i}");
                let j = (i + 5) % 24;
                e[j / 8] ^= 1 << (j % 8);
                assert_eq!(hamming24(&e), None, "bits {i} and {j}");
            }
        }
    }

    #[test]
    fn alphabets_have_a_character_for_every_code() {
        assert!(NATIONAL.iter().all(|n| n.chars().count() == NATIONAL_AT.len()));
        assert!(SIGNS.iter().all(|n| n.chars().count() == 16));
        assert_eq!(LATIN_BY_CYRILLIC.chars().count(), 32);
        assert_eq!(HEBREW.chars().count(), 0x7F - 0x5B);
        for set in CYRILLIC.iter().chain([&GREEK]) {
            assert_eq!([set[0].chars().count(), set[1].chars().count()], [32, 31]);
        }
        assert!(ACCENTED.iter().all(|a| a.chars().count() % 2 == 0));
        let word = |designation: u8, codes: &[u8]| codes.iter().map(|&c| Alphabet::of(designation).char(c)).collect::<String>();
        assert_eq!(word(0o00, b"#$@[\\]"), "£$@←½→");
        assert_eq!(word(0o01, b"[\\]{|}~"), "ÄÖÜäöüß");
        assert_eq!(word(0o10, b"$@[\\]^_{|"), "ńąŻŚŁćóżś");
        assert_eq!(word(0o44, b"NOWOSTI"), "НОВОСТИ");
        assert_eq!(word(0o67, b"EJO"), "ΕΚΟ");
        assert_eq!(word(0o125, &[0x79, 0x6C, 0x65, 0x6D]), "\u{5E9}\u{5DC}\u{5D5}\u{5DD}");
    }

    #[test]
    fn a_page_comes_with_its_letters_colours_and_blocks() {
        let mut t = Teletext::new(0x104, "pol");
        let sent = page(100, &[(1, "\x03Pogoda\x01dziś: żółć"), (3, "\x12\x7F\x1A\x35A\x1E\x11!"), (24, "\x01Sport")]);
        let sent = synth::Page { region: 1, links: vec![200, 101, 899], ..sent };
        let got = receive(&mut t, &[sent], 90_000);
        assert_eq!(got.len(), 1);
        let p = &got[0];
        assert_eq!((p.number, p.at, p.boxed), (100, Some(1_000_000), false));
        assert_eq!(text(p, 0), "  100   Demo");
        assert_eq!(text(p, 1), " Pogoda dziś: żółć");
        assert_eq!(text(p, 24), " Sport");
        assert_eq!(p.links, [Some(200), Some(101), Some(899), None, None, None]);
        let at = |row: usize, col: usize| p.cells[row * COLS + col];
        assert_eq!([at(1, 0), at(1, 1), at(1, 8)].map(|c| c >> cell::FG & 7), [7, 3, 1]);
        // all six blocks; with gaps, four of them; a capital among them; and the last blocks held where a code stands
        let char = |col: usize| at(3, col) & 0x1F_FFFF;
        assert_eq!(char(1), cell::MOSAIC | 0x3F);
        assert_eq!(char(2), SPACE as u32);
        assert_eq!(char(3), cell::MOSAIC | cell::SEPARATED | 0b010101);
        assert_eq!(char(4), 'A' as u32);
        assert_eq!([char(5), char(6)], [char(3); 2]);
        assert_eq!([at(3, 5), at(3, 6), at(3, 7)].map(|c| c >> cell::FG & 7), [2, 2, 1]);
    }

    #[test]
    fn letters_the_alphabet_lacks_come_over_the_page() {
        let mut t = Teletext::new(0x104, "ger");
        let sent = synth::Page { national: 1, ..page(201, &[(2, "Dvořák und Łódź"), (24, "Señor 5½ «»")]) };
        let got = receive(&mut t, &[sent], 0);
        assert_eq!((text(&got[0], 2), text(&got[0], 24)), ("Dvořák und Łódź".into(), "Señor 5½ «»".into()));
    }

    #[test]
    fn tall_and_wide_letters_take_the_cells_beside_them() {
        let mut t = Teletext::new(0x104, "eng");
        let got = receive(&mut t, &[page(300, &[(5, "a\x0DB\x04\x1D\x0Fc"), (6, "hidden"), (7, "x")])], 0);
        let p = &got[0];
        let at = |row: usize, col: usize| p.cells[row * COLS + col];
        assert_eq!(at(5, 0) & (cell::TALL | cell::WIDE), 0);
        assert_eq!(at(5, 2) & (cell::TALL | cell::WIDE), cell::TALL);
        assert_eq!((at(5, 6) & 0x1F_FFFF, at(5, 6) >> 30), ('c' as u32, 3));
        assert_eq!((text(p, 6), text(p, 7)), (String::new(), "x".into()));
        // the row below has the background of the one above
        assert_eq!([at(6, 0), at(6, 6)].map(|c| c >> cell::BG & 7), [0, 4]);
    }

    #[test]
    fn subtitles_leave_the_picture_around_them() {
        let mut t = Teletext::new(0x104, "eng");
        let sent = synth::Page { subtitle: true, ..page(888, &[(20, " \x0B\x0BHello\x0A\x0A")]) };
        let got = receive(&mut t, &[sent.clone()], 0);
        let p = &got[0];
        assert!(p.boxed);
        let clear: Vec<usize> = (0..CELLS).filter(|&i| p.cells[i] & cell::CLEAR == 0).collect();
        // from the second of the codes that open the box to the first of those that close it
        assert_eq!(clear, (20 * COLS + 2..20 * COLS + 9).collect::<Vec<_>>());
        assert_eq!(text(p, 20), "   Hello");
        // and an empty page takes them off
        let got = receive(&mut t, &[synth::Page { rows: vec![], ..sent }], 90_000);
        assert!(got[0].cells.iter().all(|c| c & cell::CLEAR != 0));
    }

    #[test]
    fn a_header_from_another_magazine_ends_a_page_when_pages_come_in_a_row() {
        let mut t = Teletext::new(0x104, "eng");
        let serial = |p: synth::Page| synth::lines(&synth::Page { serial: true, ..p });
        let (a, b) = (serial(page(100, &[(1, "one"), (2, "more")])), serial(page(200, &[(1, "two")])));
        let mut lines = vec![a[0].clone(), a[1].clone(), b[0].clone(), a[2].clone(), b[1].clone()];
        for l in &lines {
            t.line(l, None);
        }
        let got = t.take();
        assert_eq!([text(&got[0], 1), text(&got[0], 2), text(&got[1], 1)], ["one", "", "two"]);
        // in parallel every magazine goes on with its own
        for i in [0, 2] {
            lines[i][9] = coded8(0);
        }
        for l in &lines {
            t.line(l, None);
        }
        let got = t.take();
        assert_eq!([text(&got[0], 1), text(&got[0], 2), text(&got[1], 1)], ["one", "more", "two"]);
    }

    #[test]
    fn errors_leave_what_came_before() {
        let mut t = Teletext::new(0x104, "eng");
        let lines = synth::lines(&page(100, &[(1, "Good evening")]));
        for l in &lines {
            t.line(l, None);
        }
        t.take();
        let mut again = lines.clone();
        // the header of a page that is sent again without erasing it, and a letter wrong
        again[0][5] = coded8(0);
        again[1][2 + 5] ^= 4;
        for l in &again {
            t.line(l, None);
        }
        assert_eq!(text(&t.take()[0], 1), "Good evening");
        // a header that can't be read: its rows aren't the last page's
        let mut other = synth::lines(&page(100, &[(1, "Good night")]));
        other[0][2] ^= 3;
        for l in &other {
            t.line(l, None);
        }
        assert!(t.take().is_empty());
    }

    #[test]
    fn pages_that_take_turns_replace_each_other() {
        let mut t = Teletext::new(0x104, "eng");
        let turn = |sub: u16, rows: &[(u8, &str)]| synth::Page { sub, ..page(150, rows) };
        assert_eq!(receive(&mut t, &[turn(1, &[(1, "first"), (2, "only here")])], 0)[0].sub, 1);
        let got = receive(&mut t, &[turn(2, &[(1, "second")])], 0);
        assert_eq!((got[0].sub, text(&got[0], 1), text(&got[0], 2)), (2, "second".into(), String::new()));
    }

    #[test]
    fn noise_and_other_data_give_no_page() {
        let mut t = Teletext::new(0x104, "eng");
        let mut x = 1u32;
        let mut noise = |n: usize| (0..n).map(|_| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as u8 }).collect::<Vec<u8>>();
        let mut cc = 0;
        for _ in 0..300 {
            let mut es = noise(1000);
            es[0] = 0x10;
            t.push(&packetize(0x104, &audio_pes(0, &es), &mut cc), None);
            // subtitles' pictures come the same way, with another identifier
            es[0] = 0x20;
            t.push(&packetize(0x104, &audio_pes(0, &es), &mut cc), None);
            t.push(&noise(188 * 4), None);
        }
        assert!(t.take().is_empty());
        // pages of data for receivers have numbers nobody can ask for
        assert_eq!([0x100, 0x1F4, 0x199, 0x899, 0x8FF, 0x900].map(decimal), [Some(100), None, Some(199), Some(899), None, None]);
    }
}
