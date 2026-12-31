//! The text of a television programme: its teletext, and its subtitles as teletext pages, as pictures, or as captions within
//! the video. A programme's map table lists them with their languages, but not the captions.

use serde::Serialize;

use crate::captions::Captions;
use crate::dvb_subtitles::{Cue, Subtitles};
use crate::mpeg_ts::descriptors;
use crate::teletext::{Shown, Teletext};

/// How subtitles come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The programme's teletext, from its page 100 or another that `page` names.
    Teletext,
    /// Subtitles on the teletext page `page`, or the captions of channel 1 to 4 turned into one.
    Page,
    /// Subtitles as pictures (DVB), `page` and `shared` being their numbers in the stream.
    Pictures,
}

/// A text stream, or a part of one, as the map table describes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Text {
    pub kind: Kind,
    /// ISO 639-2.
    pub language: String,
    /// For people who don't hear well: who speaks and what sounds there are, too.
    pub hearing: bool,
    pub page: u16,
    #[serde(skip)]
    shared: u16,
    #[serde(skip)]
    pub pid: u16,
}

/// The texts of an elementary stream by its descriptors (EN 300 468, clauses 6.2.42 and 6.2.44).
pub fn described(pid: u16, loop_: &[u8]) -> Vec<Text> {
    let language = |b: &[u8]| String::from_utf8_lossy(&b[..3]).to_lowercase();
    let mut out = Vec::new();
    for (tag, c) in descriptors(loop_) {
        match tag {
            0x56 => out.extend(c.chunks_exact(5).filter_map(|e| {
                let kind = match e[3] >> 3 {
                    1 => Kind::Teletext,
                    2 | 5 => Kind::Page,
                    _ => return None,
                };
                let magazine = if e[3] & 7 == 0 { 8 } else { e[3] & 7 } as u16;
                let page = magazine * 100 + (e[4] >> 4) as u16 * 10 + (e[4] & 15) as u16;
                Some(Text { kind, language: language(e), hearing: e[3] >> 3 == 5, page, shared: 0, pid })
            })),
            0x59 => out.extend(c.chunks_exact(8).filter(|e| matches!(e[3], 0x10..=0x15 | 0x20..=0x25)).map(|e| Text {
                kind: Kind::Pictures, language: language(e), hearing: e[3] >= 0x20, page: u16::from_be_bytes([e[4], e[5]]), shared: u16::from_be_bytes([e[6], e[7]]), pid,
            })),
            _ => {}
        }
    }
    out
}

/// Reads the texts of the programme that is watched.
#[derive(Default)]
pub struct Texts {
    pub list: Vec<Text>,
    teletext: Option<Teletext>,
    subtitles: Vec<(usize, Subtitles)>,
    /// Pictures to show, with their place in the list.
    pub cues: Vec<(usize, Cue)>,
    /// The programme's MPEG-2 video goes in here too.
    pub captions: Captions,
}

impl Texts {
    /// The list, and the captions that have come after it.
    pub fn all(&self) -> Vec<Text> {
        let captions = self.captions.heard().map(|page| Text { kind: Kind::Page, language: String::new(), hearing: true, page, shared: 0, pid: 0 });
        self.list.iter().cloned().chain(captions).collect()
    }

    /// The programme's texts by its latest map table; whether they are others than before.
    pub fn set(&mut self, list: Vec<Text>) -> bool {
        if list == self.list {
            return false;
        }
        let teletext = list.iter().find(|t| t.kind != Kind::Pictures);
        self.teletext = teletext.map(|t| Teletext::new(t.pid, &t.language));
        let pictures = list.iter().enumerate().filter(|(_, t)| t.kind == Kind::Pictures);
        self.subtitles = pictures.map(|(i, t)| (i, Subtitles::new(t.pid, t.page, t.shared))).collect();
        self.cues.clear();
        self.list = list;
        true
    }

    pub fn pids(&self) -> impl Iterator<Item = u16> + '_ {
        self.teletext.iter().map(|t| t.pid).chain(self.subtitles.iter().map(|(_, s)| s.pid))
    }

    /// TS packets of the multiplex; `now`: about where the programme is, in µs of its clock.
    pub fn push(&mut self, packets: &[u8], now: Option<i64>) {
        if let Some(t) = &mut self.teletext {
            t.push(packets, now);
        }
        for (i, s) in &mut self.subtitles {
            let mut cues = Vec::new();
            s.push(packets, now, &mut cues);
            self.cues.extend(cues.into_iter().map(|c| (*i, c)));
        }
    }

    /// The teletext pages that came or changed since the last call.
    pub fn take_pages(&mut self) -> Vec<Shown> {
        let mut pages = self.teletext.as_mut().map(|t| t.take()).unwrap_or_default();
        pages.extend(self.captions.take_pages());
        pages
    }
}

/// The demo's teletext and subtitles, everything in them made up.
pub mod synth {
    use crate::dvb_subtitles::synth::{display_set, Region};
    use crate::mpeg_ts::synth::{desc, Mux};
    use crate::teletext::synth::{data, lines, Page};

    /// Pictures a second, for the packets of teletext; and the lines in each.
    const FPS: f64 = 25.0;
    const LINES: usize = 8;
    /// Subtitles change this often and are gone for the last second of it.
    const EVERY_S: u64 = 5;

    const SAID: [&str; 4] = ["Did you hear that?", "It came from the harbour.", "Then we have to go back.", "Not before the tide turns."];

    /// Pixels, two by three a character.
    fn blocks(art: &[&str]) -> Vec<String> {
        let on = |x: usize, y: usize| art.get(y).and_then(|l| l.as_bytes().get(x)) == Some(&b'#');
        let width = art.iter().map(|l| l.len()).max().unwrap_or(0).div_ceil(2);
        let char = |c: usize, r: usize| {
            let p = (0..6).fold(0, |p, i| p | (on(2 * c + i % 2, 3 * r + i / 2) as u32) << i);
            char::from_u32(crate::teletext::cell::MOSAIC | p).unwrap()
        };
        (0..art.len().div_ceil(3)).map(|r| (0..width).map(|c| char(c, r)).collect()).collect()
    }

    const SUN: [&str; 12] = [
        "......##......", "..#...##...#..", "...#......#...", ".....####.....", "....######....", "##.########.##", "##.########.##", "....######....",
        ".....####.....", "...#......#...", "..#...##...#..", "......##......",
    ];
    const CLOUD: [&str; 12] = [
        "..............", "......####....", "....########..", "..###########.", ".#############", "##############", "##############", ".############.",
        "..............", "..#..#..#..#..", ".#..#..#..#...", "..............",
    ];

    fn pages() -> Vec<Page> {
        let title = |t: &str| (1u8, format!("\x04\x1D\x03\x0D{t:<36}"));
        let go = |t: &str, page: u16| format!("\x06{t:.<32}\x07{page}");
        let links = "\x01News    \x02Sport    \x03Television  \x06Weather";
        let page = |number: u16, sub: u16, rows: Vec<(u8, String)>| Page {
            number, sub, header: "Demo Text".into(), links: vec![110, 150, 200, 300], rows: [rows, vec![(24, links.into())]].concat(), ..Default::default()
        };
        let story = |t: &str, text: &[&str]| {
            [vec![title("News"), (4, format!("\x03{t}"))], text.iter().enumerate().map(|(i, l)| (6 + i as u8, format!("\x07{l}"))).collect()].concat()
        };
        let mut weather = vec![title("Weather"), (12, "\x07  Coast  \x0317\x07         Hills \x03  9".into()), (15, "\x06Wind from the west, showers by night.".into())];
        for (i, (sun, cloud)) in blocks(&SUN).into_iter().zip(blocks(&CLOUD)).enumerate() {
            weather.push((5 + i as u8, format!("  \x13{sun}          \x17{cloud}")));
        }
        let table = [("Harbour Rovers", 14, 31), ("Mill Town", 14, 29), ("Upper Valley", 13, 24), ("Old Bridge", 14, 20), ("Lakeside", 13, 11)];
        let mut sport = vec![title("Sport"), (4, "\x03First division         games  points".into())];
        sport.extend(table.iter().enumerate().map(|(i, (t, g, p))| (6 + i as u8, format!("\x07{t:<24}{g:>4}\x06{p:>7}"))));
        let letters = [
            ("Polish", "zażółć gęślą jaźń"), ("Czech", "příliš žluťoučký kůň"), ("German", "zwölf große Boxkämpfer"), ("French", "où est passé le garçon ?"),
            ("Spanish", "¿dónde está el niño?"), ("Danish", "blåbærgrød og øl"), ("Hungarian", "tükörfúrógép, őr"), ("Signs", "½ ¼ © ® ™ ♪ ← → ↑ ° ÷ ×"),
        ];
        let mut signs = vec![title("Letters and signs")];
        signs.extend(letters.iter().enumerate().map(|(i, (l, t))| (4 + 2 * i as u8, format!("\x06{l:<10}\x07{t}"))));
        let on = [("18:30", "Regional magazine"), ("19:15", "Evening news"), ("19:45", "Weather"), ("20:00", "Film: Seven Letters"), ("22:00", "Unsolved"), ("23:00", "Late news")];
        let mut tonight = vec![title("Television tonight")];
        tonight.extend(on.iter().enumerate().map(|(i, (at, t))| (4 + 2 * i as u8, format!("\x03{at} \x07{t}"))));
        vec![
            page(100, 0, vec![
                title("Demo Text"), (4, go("News ", 110)), (6, go("Sport ", 150)), (8, go("Television tonight ", 200)), (10, go("Weather ", 300)),
                (12, go("Letters and signs ", 400)), (14, go("Quiz ", 450)), (16, go("Subtitles ", 888)), (20, "\x02Everything here is made up.".into()),
            ]),
            page(110, 0, vec![title("News"), (4, go("Ferry back in service ", 111)), (6, go("Library open on Sundays ", 112))]),
            page(111, 0, story("Ferry back in service", &["The ferry across the bay sails again", "after two weeks in the dock. It leaves", "every hour from seven in the morning.", "", "Bicycles travel free until spring."])),
            page(112, 0, story("Library open on Sundays", &["Readers asked for it for years: from", "next month the town library opens its", "doors on Sundays too, from ten to four."])),
            page(150, 0, sport),
            page(200, 0, tonight),
            page(300, 1, weather.clone()),
            page(300, 2, [weather, vec![(17, "\x07Tomorrow dry, with fog in the valleys.".into())]].concat()),
            page(400, 0, signs),
            page(450, 0, vec![title("Quiz"), (5, "\x07Which bird can fly backwards?".into()), (8, "\x03\x18The hummingbird.".into())]),
        ]
    }

    /// Teletext of `service` on `pid`, with subtitles on page 888.
    pub fn teletext(mux: &mut Mux, service: u16, pid: u16, packets_per_s: f64) {
        let all: Vec<Vec<u8>> = pages().iter().flat_map(lines).collect();
        let mut next = all.into_iter().cycle();
        let descriptor = desc(0x56, &[b'e', b'n', b'g', 1 << 3 | 1, 0x00, b'e', b'n', b'g', 2 << 3, 0x88]);
        mux.feed_text(service, pid, descriptor, FPS, packets_per_s, Box::new(move |n| {
            let (s, first) = (n / FPS as u64, n % FPS as u64 == 0);
            let mut some: Vec<Vec<u8>> = next.by_ref().take(LINES).collect();
            if first && matches!(s % EVERY_S, 0 | 4) {
                let text = SAID[(s / EVERY_S) as usize % SAID.len()];
                let row = format!("{:1$}\x0D\x0B\x0B{text}\x0A\x0A", "", (36 - text.len()) / 2);
                let rows = if s % EVERY_S == 0 { vec![(21, row)] } else { vec![] };
                some.splice(0..0, lines(&Page { number: 888, subtitle: true, rows, ..Default::default() }));
            }
            data(&some)
        }));
    }

    /// The pictures of subtitles of `service` on `pid`, on a screen of 1920 by 1080: codes from 0, nothing, by 1, the ground
    /// of the text, to 15, the text.
    pub fn pictures(mux: &mut Mux, service: u16, pid: u16, packets_per_s: f64, shown: Vec<Region>) {
        let descriptor = desc(0x59, &[b'e', b'n', b'g', 0x14, 0, 1, 0, 1]);
        let colours: Vec<[u8; 4]> = (0..16u8).map(|c| match c {
            0 => [0; 4],
            _ => [[(c - 1) * 18; 3].as_slice(), &[150 + c * 7]].concat().try_into().unwrap(),
        }).collect();
        mux.feed_text(service, pid, descriptor, 1.0, packets_per_s, Box::new(move |s| {
            let set = |r: &[Region]| display_set(1, s as u8 & 15, (1920, 1080), r, &colours);
            match (s % EVERY_S, shown.get((s / EVERY_S) as usize % shown.len().max(1))) {
                (0, Some(r)) => set(std::slice::from_ref(r)),
                (4, Some(_)) => set(&[]),
                _ => Vec::new(),
            }
        }));
    }

    /// What the demo's subtitles say, to be drawn by whoever has letters.
    pub fn said() -> Vec<&'static str> {
        SAID.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_tell_languages_and_pages() {
        let teletext = [0x56, 15, b'p', b'o', b'l', 0x09, 0x00, b'p', b'o', b'l', 0x10, 0x88, b'e', b'n', b'g', 0x2F, 0x77];
        let pictures = [0x59, 16, b'E', b'N', b'G', 0x14, 0, 3, 0, 9, b'd', b'e', b'u', 0x20, 0, 4, 0, 4];
        let all = described(0x104, &[&teletext[..], &pictures].concat());
        let told: Vec<_> = all.iter().map(|t| (t.kind, t.language.as_str(), t.page, t.hearing)).collect();
        assert_eq!(told, [
            (Kind::Teletext, "pol", 100, false), (Kind::Page, "pol", 888, false), (Kind::Page, "eng", 777, true),
            (Kind::Pictures, "eng", 3, false), (Kind::Pictures, "deu", 4, true),
        ]);
        let mut t = Texts::default();
        assert!(t.set(all.clone()) && !t.set(all));
        assert_eq!(t.pids().collect::<Vec<_>>(), [0x104; 3]);
    }

    /// The texts of a made-up multiplex's first programme after `packets` of it.
    fn read(mux: &mut crate::mpeg_ts::synth::Mux, packets: usize) -> (Texts, Vec<Shown>) {
        let mut d = crate::mpeg_ts::Demux::new();
        let (mut t, mut pages) = (Texts::default(), Vec::new());
        for i in 0..packets {
            d.push(&mux.packet());
            if i % 100 == 99 {
                if t.set(d.texts_of(0x0301)) {
                    d.pass(&t.pids().collect::<Vec<_>>());
                }
                t.push(&d.take_passed(), None);
                pages.extend(t.take_pages());
            }
        }
        (t, pages)
    }

    #[test]
    fn the_demos_texts_come_through_a_multiplex() {
        let mut mux = crate::mpeg_ts::synth::Mux::example_dvbt();
        let rate = 6000.0;
        synth::teletext(&mut mux, 0x0301, 0x115, rate);
        let caption = crate::dvb_subtitles::synth::Region { x: 600, y: 900, width: 720, depth: 4, codes: (0..720 * 90).map(|i| (i / 7 % 16) as u8).collect() };
        synth::pictures(&mut mux, 0x0301, 0x116, rate, vec![caption]);
        let (t, pages) = read(&mut mux, 10 * rate as usize);
        assert_eq!(t.list.iter().map(|t| (t.kind, t.page)).collect::<Vec<_>>(), [(Kind::Teletext, 100), (Kind::Page, 888), (Kind::Pictures, 1)]);
        let numbers: std::collections::BTreeSet<u16> = pages.iter().map(|p| p.number).collect();
        assert_eq!(numbers.into_iter().collect::<Vec<_>>(), [100, 110, 111, 112, 150, 200, 300, 400, 450, 888]);
        // whichever stream they come in, what is said and its end are due at the same times
        let said: Vec<i64> = pages.iter().filter(|p| p.number == 888).filter_map(|p| p.at).collect();
        let shown: Vec<i64> = t.cues.iter().filter_map(|c| c.1.at).collect();
        assert!(said.len() >= 4 && said.iter().all(|at| shown.contains(at)), "{said:?} {shown:?}");
        assert_eq!(t.cues.iter().map(|c| c.1.areas.len()).take(2).collect::<Vec<_>>(), [1, 0]);
        let last = |n: u16| pages.iter().rfind(|p| p.number == n).unwrap();
        let text = |n: u16, row: usize| last(n).cells[row * 40..][..40].iter().filter_map(|c| char::from_u32(c & 0x1F_FFFF)).collect::<String>().trim().to_string();
        assert_eq!((text(400, 4), text(400, 16)), ("Polish     zażółć gęślą jaźń".into(), "Hungarian  tükörfúrógép, őr".into()));
        assert_eq!(last(100).links[..4], [Some(110), Some(150), Some(200), Some(300)]);
    }
}
