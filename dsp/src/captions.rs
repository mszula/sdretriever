//! Closed captions of ATSC television (CTA-608, the captions of analogue sets, which A/53 has digital stations send along
//! in the user data of each MPEG-2 picture): 15 rows of 32 characters, that come two at a time in up to four channels.
//! They appear at once when they are ready, roll up row by row, or are written where they stand. They leave here as pages
//! of teletext that go over the picture, so that they are drawn the same way. Left out are the newer captions (CTA-708),
//! which the same stations send beside them, italics and underlining, and what is not captions: the channels' text pages
//! and the programme's data in the second field.

use crate::teletext::{cell, Shown, CELLS, COLS};
use crate::tv::Unit;

const ROWS: usize = 15;
const WIDTH: usize = 32;
const BLANK: u32 = 0;
const WHITE: u8 = 7;

/// Characters with their colours; `BLANK` where the picture shows.
type Screen = [[u32; WIDTH]; ROWS];

/// The colours of the codes that set one, as teletext counts them.
const COLOURS: [u8; 8] = [7, 2, 4, 6, 1, 3, 5, 7];
/// What stands for the few codes that differ from ASCII, and the two pages of special characters.
const OTHERS: [(u8, char); 10] =
    [(0x27, '’'), (0x2A, 'á'), (0x5C, 'é'), (0x5E, 'í'), (0x5F, 'ó'), (0x60, 'ú'), (0x7B, 'ç'), (0x7C, '÷'), (0x7D, 'Ñ'), (0x7E, 'ñ')];
const SPECIAL: &str = "®°½¿™¢£♪à èâêîôû";
const WEST: &str = "ÁÉÓÚÜü‘¡*’—©℠•“”ÀÂÇÈÊËëÎÏïÔÙùÛ«»";
const MORE: &str = "ÃãÍÌìÒòÕõ{}\\^_¦~ÄäÖöß¥¤│ÅåØø┌┐└┘";

#[derive(Clone, Copy, PartialEq)]
enum Style {
    /// Written unseen, shown when it is ready.
    PopOn,
    /// So many rows, the last one written, that move up.
    RollUp(usize),
    PaintOn,
    /// The channel's text pages, which are no captions.
    Text,
}

/// One of the four channels.
struct Channel {
    style: Option<Style>,
    shown: Screen,
    hidden: Screen,
    row: usize,
    col: usize,
    colour: u8,
}

impl Channel {
    fn new() -> Channel {
        Channel { style: None, shown: [[BLANK; WIDTH]; ROWS], hidden: [[BLANK; WIDTH]; ROWS], row: ROWS - 1, col: 0, colour: WHITE }
    }

    fn put(&mut self, c: char) {
        let screen = match self.style {
            None | Some(Style::Text) => return,
            Some(Style::PopOn) => &mut self.hidden,
            _ => &mut self.shown,
        };
        screen[self.row][self.col] = c as u32 | (self.colour as u32) << cell::FG;
        // the last column is written over and over
        self.col = (self.col + 1).min(WIDTH - 1);
    }

    fn back(&mut self) {
        self.col = self.col.saturating_sub(1);
        let (row, col) = (self.row, self.col);
        match self.style {
            Some(Style::PopOn) => self.hidden[row][col] = BLANK,
            _ => self.shown[row][col] = BLANK,
        }
    }

    /// Two bytes of a code; `a` without the bit that tells the channel.
    fn code(&mut self, a: u8, b: u8) {
        match (a, b) {
            // where to go on, and in which colour or how far in
            (0x10..=0x17, 0x40..=0x7F) => {
                let row = match a {
                    0x10 => 10,
                    0x11 | 0x12 => (a as usize - 0x11) * 2,
                    0x13 | 0x14 => (a as usize - 0x13) * 2 + 11,
                    _ => (a as usize - 0x15) * 2 + 4,
                } + (b >> 5 & 1) as usize;
                let row = row.min(ROWS - 1);
                if let (Some(Style::RollUp(n)), true) = (self.style, row != self.row) {
                    // the rows that roll move with their last one
                    let rows: Vec<[u32; WIDTH]> = (0..n).map(|k| self.row.checked_sub(k).map_or([BLANK; WIDTH], |r| self.shown[r])).collect();
                    self.shown = [[BLANK; WIDTH]; ROWS];
                    rows.into_iter().enumerate().filter(|(k, _)| *k <= row).for_each(|(k, r)| self.shown[row - k] = r);
                }
                self.row = row;
                let what = b >> 1 & 15;
                (self.colour, self.col) = if what < 8 { (COLOURS[what as usize], 0) } else { (WHITE, (what as usize - 8) * 4) };
            }
            // a colour in the middle of a row takes a space
            (0x11, 0x20..=0x2F) => {
                self.colour = COLOURS[(b >> 1 & 7) as usize];
                self.put(' ');
            }
            (0x11, 0x30..=0x3F) => self.put(SPECIAL.chars().nth(b as usize - 0x30).unwrap_or(' ')),
            // these come after a plainer one, for sets that don't know them
            (0x12 | 0x13, 0x20..=0x3F) => {
                self.back();
                self.put(if a == 0x12 { WEST } else { MORE }.chars().nth(b as usize - 0x20).unwrap_or(' '));
            }
            (0x17, 0x21..=0x23) => self.col = (self.col + b as usize - 0x20).min(WIDTH - 1),
            (0x14 | 0x15, 0x20..=0x2F) => self.control(b),
            _ => {}
        }
    }

    fn control(&mut self, b: u8) {
        match b {
            0x20 => self.style = Some(Style::PopOn),
            0x21 => self.back(),
            0x24 => {
                let (row, col) = (self.row, self.col);
                let screen = if self.style == Some(Style::PopOn) { &mut self.hidden } else { &mut self.shown };
                screen[row][col..].fill(BLANK);
            }
            0x25..=0x27 => {
                if !matches!(self.style, Some(Style::RollUp(_))) {
                    (self.shown, self.hidden) = ([[BLANK; WIDTH]; ROWS], [[BLANK; WIDTH]; ROWS]);
                    (self.row, self.col) = (ROWS - 1, 0);
                }
                self.style = Some(Style::RollUp(b as usize - 0x23));
            }
            0x29 => self.style = Some(Style::PaintOn),
            0x2A | 0x2B => self.style = Some(Style::Text),
            0x2C => self.shown = [[BLANK; WIDTH]; ROWS],
            0x2D => {
                if let Some(Style::RollUp(n)) = self.style {
                    let first = (self.row + 1).saturating_sub(n);
                    self.shown.copy_within(first + 1..=self.row, first);
                    self.shown[self.row] = [BLANK; WIDTH];
                    self.col = 0;
                }
            }
            0x2E => self.hidden = [[BLANK; WIDTH]; ROWS],
            0x2F => {
                self.style = Some(Style::PopOn);
                std::mem::swap(&mut self.shown, &mut self.hidden);
            }
            _ => {}
        }
    }

    /// The screen as a page over the picture: its upper rows from the top, the lower ones down to the bottom, and a bit of
    /// the ground around the words.
    fn page(&self, number: u16, at: Option<i64>) -> Shown {
        const LEFT: usize = (COLS - WIDTH) / 2;
        let mut cells = vec![' ' as u32 | (WHITE as u32) << cell::FG | cell::CLEAR; CELLS];
        for (r, row) in self.shown.iter().enumerate() {
            let line = if r < ROWS / 2 { r + 1 } else { r + 9 } * COLS + LEFT;
            for (c, _) in row.iter().enumerate().filter(|(_, v)| **v != BLANK) {
                for near in [c, c + 2] {
                    cells[line + near - 1] &= !cell::CLEAR;
                }
            }
            for (c, v) in row.iter().enumerate().filter(|(_, v)| **v != BLANK) {
                cells[line + c] = *v;
            }
        }
        let boxed = self.shown.iter().flatten().any(|v| *v != BLANK);
        Shown { number, sub: 0, at, boxed, links: [None; 6], cells }
    }
}

/// The captions of one programme.
pub struct Captions {
    channels: [Channel; 4],
    /// Of each field: the channel that its characters are of, the last code, which is sent twice, and whether the
    /// programme's data are going on.
    fields: [(usize, Option<(u8, u8)>, bool); 2],
    /// The data of the last picture that others are predicted from: it is sent before those shown before it.
    held: Option<(Option<i64>, Vec<(usize, u8, u8)>)>,
    pages: Vec<Shown>,
}

impl Default for Captions {
    fn default() -> Captions {
        Captions { channels: std::array::from_fn(|_| Channel::new()), fields: [(0, None, false), (2, None, false)], held: None, pages: Vec::new() }
    }
}

impl Captions {
    /// Access units of MPEG-2 video.
    pub fn push(&mut self, units: &[Unit]) {
        for u in units {
            let Some((b_picture, pairs)) = data_of(&u.data) else { continue };
            let now = (u.pts_us, pairs);
            let next = if b_picture { Some(now) } else { self.held.replace(now) };
            if let Some((at, pairs)) = next {
                self.read(at, &pairs);
            }
        }
    }

    /// The channels that captions have come in: 1 to 4.
    pub fn heard(&self) -> impl Iterator<Item = u16> + '_ {
        self.channels.iter().zip(1..).filter(|(c, _)| c.style.is_some_and(|s| s != Style::Text)).map(|(_, n)| n)
    }

    /// The screens that changed since the last call, by their channel's number.
    pub fn take_pages(&mut self) -> Vec<Shown> {
        std::mem::take(&mut self.pages)
    }

    fn read(&mut self, at: Option<i64>, pairs: &[(usize, u8, u8)]) {
        let before: Vec<Screen> = self.channels.iter().map(|c| c.shown).collect();
        for &(field, a, b) in pairs {
            self.pair(field, a, b);
        }
        for (i, (c, before)) in self.channels.iter().zip(before).enumerate() {
            if c.shown != before {
                self.pages.push(c.page(i as u16 + 1, at));
            }
        }
    }

    fn pair(&mut self, field: usize, a: u8, b: u8) {
        // a byte with a wrong parity is no character, and no code
        let good = |v: u8| (v.count_ones() % 2 == 1).then_some(v & 0x7F);
        let (a, b) = (good(a), good(b));
        let (channel, last, data) = &mut self.fields[field];
        if (a, b) == (Some(0), Some(0)) {
            return;
        }
        if let (Some(a @ 0x10..=0x1F), Some(b @ 0x20..)) = (a, b) {
            *data = false;
            *channel = 2 * field + (a >> 3 & 1) as usize;
            if last.take() == Some((a, b)) {
                return;
            }
            *last = Some((a, b));
            // the second field has codes of its own for what the first one says with 14
            self.channels[*channel].code(a & 0x17, b);
            return;
        }
        *last = None;
        if let (1, Some(a @ 0x01..=0x0F)) = (field, a) {
            *data = a != 0x0F;
            return;
        }
        if *data {
            return;
        }
        for c in [a, b].into_iter().flatten().filter(|c| *c >= 0x20) {
            self.channels[*channel].put(match c {
                0x7F => '█',
                _ => OTHERS.iter().find(|o| o.0 == c).map_or(c as char, |o| o.1),
            });
        }
    }
}

/// Whether a picture is one that no other is predicted from, and the bytes of the captions in it, with the field of each
/// pair. None: not a picture.
fn data_of(unit: &[u8]) -> Option<(bool, Vec<(usize, u8, u8)>)> {
    let mut b_picture = None;
    let mut pairs = Vec::new();
    let mut at = 0;
    while let Some(i) = unit[at..].windows(3).position(|w| w == [0, 0, 1]) {
        let rest = &unit[at + i + 3..];
        at += i + 3;
        match rest {
            [0x00, _, t, ..] => b_picture = Some(t >> 3 & 7 == 3),
            // slices: the picture itself, with nothing more of this kind
            [0x01..=0xAF, ..] => break,
            [0xB2, b'G', b'A', b'9', b'4', 3, flags, _, data @ ..] if flags & 0x40 != 0 => {
                for t in data.chunks_exact(3).take((flags & 0x1F) as usize) {
                    if t[0] & 0x04 != 0 && t[0] & 3 < 2 {
                        pairs.push(((t[0] & 1) as usize, t[1], t[2]));
                    }
                }
            }
            _ => {}
        }
    }
    b_picture.map(|b| (b, pairs))
}

/// Captions put into made-up pictures.
pub mod synth {
    /// A picture's header and user data; `kind`: 1 to 3 for I, P and B. `pairs`: the field and two bytes without parity.
    pub fn picture(kind: u8, pairs: &[(u8, u8, u8)]) -> Vec<u8> {
        let odd = |v: u8| v | ((v.count_ones() + 1) as u8 & 1) << 7;
        let mut out = vec![0, 0, 1, 0, 0, kind << 3, 0, 0, 0, 0, 1, 0xB2, b'G', b'A', b'9', b'4', 3, 0x40 | pairs.len() as u8, 0xFF];
        for &(field, a, b) in pairs {
            out.extend([0xFC | field, odd(a), odd(b)]);
        }
        out.extend([0xFF, 0, 0, 1, 1, 0x55]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Codes as numbers of two bytes, and text.
    enum Say<'a> {
        Code(u16),
        Text(&'a str),
    }
    use Say::*;

    fn pairs(say: &[Say]) -> Vec<(u8, u8)> {
        say.iter().flat_map(|s| match s {
            Code(c) => vec![((c >> 8) as u8, *c as u8); 2],
            Text(t) => t.as_bytes().chunks(2).map(|c| (c[0], *c.get(1).unwrap_or(&0))).collect(),
        }).collect()
    }

    /// One pair a picture, 30 a second from 1 s on.
    fn units(field: u8, say: &[Say]) -> Vec<Unit> {
        let unit = |(i, (a, b)): (usize, (u8, u8))| Unit { pts_us: Some(1_000_000 + i as i64 * 33_333), key: false, data: synth::picture(3, &[(field, a, b)]) };
        pairs(say).into_iter().enumerate().map(unit).collect()
    }

    fn rows(p: &Shown) -> Vec<(usize, String)> {
        let line = |r: usize| p.cells[r * COLS..][..COLS].iter().filter_map(|c| char::from_u32(c & 0x1F_FFFF)).collect::<String>();
        (0..25).map(|r| (r, line(r).trim_end().to_string())).filter(|r| !r.1.is_empty()).collect()
    }

    fn read(field: u8, say: &[Say]) -> Vec<Shown> {
        let mut c = Captions::default();
        c.push(&units(field, say));
        c.take_pages()
    }

    #[test]
    fn captions_appear_when_they_are_ready_and_go() {
        // two rows, the second further in and yellow in the middle, shown at once; then taken off
        let say = [Code(0x1420), Code(0x142E), Code(0x1450), Text("Did you hear"), Code(0x1474), Code(0x1722), Text("that"), Code(0x112A), Text("noise?"), Code(0x142F), Text("\0\0\0\0"), Code(0x142C)];
        let pages = read(0, &say);
        assert_eq!(pages.len(), 2);
        assert_eq!(rows(&pages[0]), [(22, "    Did you hear".into()), (23, format!("{:14}that noise?", ""))]);
        assert_eq!((pages[0].number, pages[0].boxed, pages[1].boxed), (1, true, false));
        let count = pairs(&say).len();
        assert_eq!(pages[1].at, Some(1_000_000 + (count as i64 - 2) * 33_333));
        let at = |col: usize| pages[0].cells[23 * COLS + col];
        assert_eq!((at(14) >> cell::FG & 7, at(20) >> cell::FG & 7), (7, 3));
        // the ground goes one character further than the words, and the picture shows around it
        let clear: Vec<bool> = [12, 13, 14, 24, 25, 26].iter().map(|&c| at(c) & cell::CLEAR != 0).collect();
        assert_eq!(clear, [true, false, false, false, false, true]);
    }

    #[test]
    fn rows_roll_up_and_accents_replace_the_plain_letter() {
        let say = [Code(0x1525), Code(0x152D), Code(0x1470), Text("one"), Code(0x152D), Text("dos ni"), Text("*n"), Code(0x1322), Code(0x152D), Text("tE"), Code(0x1221)];
        let pages = read(1, &say);
        let last = pages.last().unwrap();
        assert_eq!(last.number, 3);
        assert_eq!(rows(last), [(22, "    dos niáÍ".into()), (23, "    tÉ".into())]);
        // in the middle of it both rows stood
        assert!(pages.iter().any(|p| rows(p) == [(22, "    one".to_string()), (23, "    dos ".to_string().trim_end().into())]));
    }

    #[test]
    fn pictures_are_put_in_the_order_they_are_shown_in() {
        // I P B B as sent, I B B P as shown
        let of = |kind: u8, at: i64, a: u8, b: u8| Unit { pts_us: Some(at), key: false, data: synth::picture(kind, &[(0, a, b)]) };
        let mut c = Captions::default();
        c.push(&[of(1, 1, 0x14, 0x29), of(2, 4, b'e', b'f'), of(3, 2, b'a', b'b'), of(3, 3, b'c', b'd'), of(2, 7, 0, 0)]);
        let pages = c.take_pages();
        assert_eq!(pages.iter().map(|p| (p.at, rows(p)[0].1.trim().to_string())).collect::<Vec<_>>(), [(Some(2), "ab".into()), (Some(3), "abcd".into()), (Some(4), "abcdef".into())]);
        assert_eq!(c.heard().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn data_text_pages_and_noise_give_nothing_or_do_no_harm() {
        // the programme's name in the second field, and a channel's text page
        assert!(read(1, &[Text("\x01\x03Seven Letters\x0F\x40")]).is_empty());
        assert!(read(0, &[Code(0x142A), Text("Weather"), Code(0x142D)]).is_empty());
        let mut x = 1u32;
        let mut rnd = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x };
        let mut c = Captions::default();
        for _ in 0..3000 {
            let mut data = synth::picture(1 + (rnd() % 3) as u8, &[(0, 0, 0), (1, 0, 0)]);
            let from = if rnd() % 5 < 4 { 20 } else { 0 };
            data[from..].iter_mut().for_each(|b| *b = rnd() as u8);
            c.push(&[Unit { pts_us: None, key: false, data }]);
        }
        assert!(c.take_pages().iter().all(|p| p.cells.len() == CELLS));
    }
}
