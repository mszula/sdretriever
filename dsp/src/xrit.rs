//! The files that geostationary weather satellites send as LRIT and HRIT (geosat.rs receives them), and the pictures in
//! them. CGMS's global specification is common to all: a file goes as CCSDS packets of up to 8190 octets, each with a
//! CRC, the first of which starts with 10 octets about the transport, and begins with header records: what kind of file
//! it is, its name, the size of a picture and how it is compressed. Each agency adds records of its own:
//!
//! - NOAA (GOES-R, "HRIT/EMWIN"): which segment of which picture this is, what product, and the parameters of its Rice
//!   compression (rice.rs), where each packet holds whole lines. The weather service's charts are GIF, EMWIN's texts
//!   plain or zipped.
//! - Roshydromet (Elektro-L): the channel and the segment. LRIT's pictures are JPEG. HRIT's are coded with EUMETSAT's
//!   wavelets, which we don't read: their names are told, and nothing is drawn.
//! - KMA (GK-2A): the segment, and the number of the key. Its data are encrypted, with keys that KMA gives to those who
//!   apply for them, not to everybody, so nothing but the names is read. A file marked as encrypted is never opened,
//!   whoever sends it.
//!
//! A picture is put together from its segments, reduced to at most `SIDE` pixels a side while it comes, in the shades it
//! is sent in. After a lost packet the line before stands in for those it held.
//!
//! From CGMS 03, NOAA's "HRIT/EMWIN" and "LRIT receiver" documents, the "Electro-L HRIT/LRIT mission-specific
//! implementation" and KMA's "LRIT mission specification"; the names of the records of GOES-R's own files from goestools'
//! description. The code is our own.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::dmr::crc_ccitt;
use crate::rice::Rice;
use crate::{gif, inflate, jpeg};

/// Pixels a side that a picture keeps at most.
pub(crate) const SIDE: usize = 2000;
/// Pictures kept with their pixels, up to 4 MB each: the latest, the app having been given the others.
const MOST_PICTURES: usize = 12;
/// Kinds of files told apart, and texts kept.
const MOST_PRODUCTS: usize = 80;
const MOST_TEXTS: usize = 20;
/// Octets of a text kept, and of a file held until it is whole.
const TEXT: usize = 6000;
const MOST_HELD: usize = 16 << 20;
/// Seconds after which a picture that got nothing more is over.
const GIVEN_UP_S: f64 = 900.0;
/// Octets in front of a file in its first packet.
const TRANSPORT: usize = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Size {
    bits: u8,
    columns: usize,
    lines: usize,
    /// 0 for none, 1 lossless, 2 lossy.
    coded: u8,
}

/// Which part of a picture a file is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Part {
    /// NOAA's number of the picture.
    picture: u16,
    /// From 0 on, and how many there are.
    index: usize,
    of: usize,
    /// Its first line in the whole picture, and that one's size, where the record says.
    line: usize,
    whole: Option<(usize, usize)>,
}

/// What a file's header records say.
#[derive(Clone, Debug, Default)]
struct Header {
    /// 0 for a picture, 1 for messages, 2 for text, 3 for keys, 128 and on for what goes round a picture.
    kind: u8,
    length: usize,
    size: Option<Size>,
    name: String,
    /// "Satellite = G19;Channel = 13;…"
    about: String,
    time_ms: Option<f64>,
    locked: bool,
    part: Option<Part>,
    /// NOAA's product, and how it is compressed in a way of its own (5 GIF, 10 ZIP).
    product: Option<u16>,
    own: u8,
    /// Pixels in a block of Rice's coding, lines in a packet.
    rice: Option<(usize, usize)>,
    /// Elektro-L's channel, and how its data are coded (1 JPEG, 3 wavelets).
    channel: Option<u8>,
    coding: Option<u8>,
}

fn u16_at(d: &[u8], at: usize) -> usize {
    (d[at] as usize) << 8 | d[at + 1] as usize
}

fn u32_at(d: &[u8], at: usize) -> usize {
    u16_at(d, at) << 16 | u16_at(d, at + 2)
}

/// The text of a record, without what doesn't print.
fn text_of(d: &[u8]) -> String {
    String::from_utf8_lossy(d).chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

/// Days from 1958, which CCSDS counts from, to 1970.
const EPOCH_DAYS: i64 = 4383;

impl Header {
    /// The header of the file that `d` begins with. None while it is not all there; Some(None) when it is none.
    fn read(d: &[u8]) -> Option<Option<Header>> {
        if d.len() < 16 {
            return None;
        }
        if d[0] != 0 || u16_at(d, 1) != 16 {
            return Some(None);
        }
        let mut h = Header { kind: d[3], length: u32_at(d, 4), ..Header::default() };
        if !(16..=1 << 16).contains(&h.length) {
            return Some(None);
        }
        let d = d.get(..h.length)?;
        let mut at = 16;
        while at + 3 <= d.len() {
            let len = u16_at(d, at + 1);
            let Some(r) = d.get(at..at + len).filter(|_| len >= 3) else { return Some(None) };
            h.record(r);
            at += len;
        }
        Some(Some(h))
    }

    fn record(&mut self, r: &[u8]) {
        match (r[0], r.len()) {
            (1, 9..) => self.size = Some(Size { bits: r[3], columns: u16_at(r, 4), lines: u16_at(r, 6), coded: r[8] }),
            (4, _) => {
                self.name = text_of(&r[3..]);
                // the flags at the end of Elektro-L's names: compressed, encrypted
                self.locked |= self.name.contains("GOMS") && self.name.rsplit('-').next().is_some_and(|f| f.contains('E'));
            }
            (5, 10..) => {
                let (days, ms) = (u16_at(r, 4) as i64 - EPOCH_DAYS, u32_at(r, 6));
                self.time_ms = (days > 0 && ms < 86_400_000).then(|| days as f64 * 86_400_000.0 + ms as f64);
            }
            (6, _) => self.about = text_of(&r[3..]),
            (7, _) => self.locked |= r[3..].iter().any(|&b| b != 0),
            // NOAA's segment: the picture's number, the segment's, its first column and line, the last segment's number and
            // the size of all
            (128, 17..) => {
                let of = u16_at(r, 11).max(1);
                // counted from 0 or from 1
                let index = u16_at(r, 5).min(of);
                self.part = Some(Part { picture: u16_at(r, 3) as u16, index, of, line: u16_at(r, 9), whole: Some((u16_at(r, 13), u16_at(r, 15))) });
            }
            // Elektro-L's: the spacecraft, the channel, the segment, the first and last planned, the coding
            (128, 13) => {
                let (n, first, last) = (u16_at(r, 6), u16_at(r, 8), u16_at(r, 10));
                if n >= first && last >= n {
                    self.part = Some(Part { index: n - first, of: last - first + 1, ..Part::default() });
                }
                (self.channel, self.coding) = (Some(r[5]), Some(r[12]));
            }
            // GK-2A's: the segment, how many, the first line
            (128, 7) => self.part = Some(Part { index: r[3].saturating_sub(1) as usize, of: r[4].max(1) as usize, line: u16_at(r, 5).saturating_sub(1), ..Part::default() }),
            (129, 14..) => (self.product, self.own) = (Some(u16_at(r, 7) as u16), r[13]),
            (131, 7..) => self.rice = Some((r[5] as usize, r[6] as usize)),
            _ => {}
        }
    }

    /// A value of `about`.
    fn told(&self, key: &str) -> Option<&str> {
        self.about.split(';').filter_map(|p| p.split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim())
    }
}

/// What a file is of.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Product {
    /// "picture", "text" or "other".
    pub kind: &'static str,
    /// The product's code ("CMIP", "ACHT", "EMWIN"), or the file's name without what changes from one to the next.
    pub code: String,
    /// "GOES-19", "Elektro-L No. 3", "GK-2A": whose picture it is. GOES passes on the other GOES's too.
    pub satellite: Option<String>,
    /// "disk", "conus", or "mesoscale" with its number.
    pub region: Option<&'static str>,
    pub sector: Option<u8>,
    pub channel: Option<u8>,
    /// The middle of the channel, µm.
    pub um: Option<f32>,
}

/// The middles of ABI's channels, µm.
const ABI_UM: [f32; 16] = [0.47, 0.64, 0.86, 1.37, 1.6, 2.2, 3.9, 6.2, 6.9, 7.3, 8.4, 9.6, 10.3, 11.2, 12.3, 13.3];
/// And of Elektro-L's.
const MSU_GS_UM: [f32; 10] = [0.6, 0.7, 0.9, 3.8, 6.4, 8.0, 8.7, 9.7, 10.7, 11.9];

impl Product {
    /// By the file's name first, which says it all, then by its records; and the time the name gives.
    fn of(h: &Header) -> (Product, Option<f64>) {
        let kind = match h.kind {
            0 => "picture",
            1 | 2 => "text",
            _ => "other",
        };
        let (mut p, time) = goes_r(&h.name).or_else(|| elektro(&h.name)).or_else(|| gk2a(&h.name)).unwrap_or_else(|| (Product { code: unnumbered(&h.name), ..Product::default() }, None));
        p.kind = kind;
        match h.product {
            Some(n @ 16..=19) => p.satellite = p.satellite.or(Some(format!("GOES-{n}"))),
            Some(9) => p.code = "EMWIN".into(),
            Some(8) => (p.kind, p.code) = ("other", "DCS".into()),
            _ => {}
        }
        if p.satellite.is_none() {
            p.satellite = h.told("Satellite").and_then(|s| s.strip_prefix('G')?.parse::<u8>().ok()).map(|n| format!("GOES-{n}"));
        }
        if p.channel.is_none() {
            p.channel = h.channel.or_else(|| h.told("Channel")?.parse().ok());
        }
        if p.region.is_none() && h.told("Region").is_some_and(|r| r.eq_ignore_ascii_case("Full Disk")) {
            p.region = Some("disk");
        }
        (p, time.or_else(|| iso(h.told("Time of frame start")?)).or(h.time_ms))
    }

    fn has_name(&self) -> bool {
        !self.code.is_empty()
    }
}

/// A name without its numbers of six digits and more (times, counts) and its ending.
fn unnumbered(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let parts: Vec<&str> = stem.split(['_', '-']).filter(|p| !p.is_empty() && p.bytes().filter(u8::is_ascii_digit).count() < 6).collect();
    parts.join("_").chars().take(40).collect()
}

/// Milliseconds since 1970 of a day (counted from 0) of a year and the seconds into it.
fn epoch_ms(year: i64, day: i64, seconds: f64) -> f64 {
    let leap = |y: i64| y / 4 - y / 100 + y / 400;
    ((year - 1970) * 365 + leap(year - 1) - leap(1969) + day) as f64 * 86_400_000.0 + seconds * 1000.0
}

/// The same of digits "YYYYMMDDhhmm", with or without seconds.
fn stamp(d: &str) -> Option<f64> {
    if d.len() < 12 || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, b: usize| d.get(a..b).map_or(Some(0), |s| s.parse::<i64>().ok());
    let (y, m, day) = (n(0, 4)?, n(4, 6)?, n(6, 8)?);
    if !(1970..2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    let leap = (y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)) as i64;
    let before = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][m as usize - 1] + if m > 2 { leap } else { 0 };
    Some(epoch_ms(y, before + day - 1, (n(8, 10)? * 3600 + n(10, 12)? * 60 + n(12, 14)?) as f64))
}

/// "2026-12-30T12:00:20.5Z"
fn iso(s: &str) -> Option<f64> {
    let digits: String = s.chars().filter(char::is_ascii_digit).take(14).collect();
    stamp(&digits)
}

/// "OR_ABI-L2-CMIPF-M6C13_G19_s20263641200203_…": the product with its region, the mode and the channel, the satellite, and
/// when the scan began (the year, its day and the time, to tenths of a second).
fn goes_r(name: &str) -> Option<(Product, Option<f64>)> {
    let rest = &name[name.find("ABI-L")?..];
    let mut dashes = rest.split('-').skip(2);
    let (full, last) = (dashes.next()?, dashes.next().unwrap_or(""));
    let (code, region, sector) = if let Some(c) = full.strip_suffix("M1") {
        (c, "mesoscale", Some(1))
    } else if let Some(c) = full.strip_suffix("M2") {
        (c, "mesoscale", Some(2))
    } else if let Some(c) = full.strip_suffix('F') {
        (c, "disk", None)
    } else {
        (full.strip_suffix('C')?, "conus", None)
    };
    let fields: Vec<&str> = last.split('_').collect();
    let channel = fields.first().and_then(|m| m.split_once('C')).and_then(|(_, c)| c.parse::<u8>().ok()).filter(|c| (1..=16).contains(c));
    let satellite = fields.iter().find_map(|f| f.strip_prefix('G')?.parse::<u8>().ok()).map(|n| format!("GOES-{n}"));
    let time = fields.iter().find_map(|f| f.strip_prefix('s').filter(|t| t.len() >= 13 && t.bytes().all(|b| b.is_ascii_digit()))).and_then(|t| {
        let n = |a: usize, b: usize| t[a..b].parse::<i64>().ok();
        let day = n(4, 7).filter(|d| (1..=366).contains(d))?;
        Some(epoch_ms(n(0, 4)?, day - 1, (n(7, 9)? * 3600 + n(9, 11)? * 60 + n(11, 13)?) as f64))
    });
    let um = channel.map(|c| ABI_UM[c as usize - 1]);
    Some((Product { code: code.into(), region: Some(region), sector, channel, satellite, um, ..Product::default() }, time))
}

/// "L-000-GOMS3_-GOMS3_4_____-10_7_346E-000001___-202612301200-C_": the satellite's number in the series, the channel by
/// its wavelength, the longitude, the segment ("PRO______" and "EPI______" go round a picture), the time.
fn elektro(name: &str) -> Option<(Product, Option<f64>)> {
    let at = name.find("GOMS")?;
    let n = name.as_bytes().get(at + 4).filter(|b| b.is_ascii_digit())? - b'0';
    let fields: Vec<&str> = name.split('-').collect();
    let um = fields.get(4).and_then(|f| {
        let mut w = f.split('_');
        Some(w.next()?.parse::<f32>().ok()? + w.next()?.parse::<f32>().ok()? / 10.0)
    });
    let channel = um.and_then(|u| MSU_GS_UM.iter().position(|m| (m - u).abs() < 0.05)).map(|i| i as u8 + 1);
    let time = fields.get(6).and_then(|t| stamp(t));
    Some((Product { code: "MSU-GS".into(), region: Some("disk"), channel, um: channel.and(um), satellite: Some(format!("Elektro-L No. {n}")), ..Product::default() }, time))
}

/// "IMG_FD_143_IR105_20261230_120000_01.lrit": the region, the channel by its wavelength, the time and the segment.
fn gk2a(name: &str) -> Option<(Product, Option<f64>)> {
    let fields: Vec<&str> = name.split(['_', '.']).collect();
    if !matches!(fields[0], "IMG" | "ADD") || fields.len() < 6 {
        return None;
    }
    let code = if fields[0] == "IMG" { fields[3].to_string() } else { fields[1].to_string() };
    // "VI006", "SW038", "WV069", "IR105": tenths of a micrometre
    let um = (fields[0] == "IMG").then(|| code.get(2..)?.parse::<f32>().ok()).flatten().map(|v| v / 10.0);
    let time = fields.windows(2).find_map(|p| stamp(&(p[0].to_string() + p[1])).filter(|_| p[0].len() == 8 && p[1].len() == 6));
    Some((Product { code, region: (fields[1] == "FD").then_some("disk"), um, satellite: Some("GK-2A".into()), ..Product::default() }, time))
}

/// A picture being put together, or one that is over.
#[derive(Clone, Debug, Serialize)]
pub struct Picture {
    pub id: u32,
    pub product: Product,
    /// When it was taken, ms since 1970.
    pub time_ms: Option<f64>,
    /// As it is kept: reduced from the size it was sent in.
    pub width: usize,
    pub height: usize,
    pub sent_width: usize,
    pub sent_height: usize,
    /// Lines that came, of `sent_height`.
    pub lines: usize,
    /// Still coming; and once it is over, whether all of it came.
    pub open: bool,
    pub whole: bool,
    /// Seconds into the stream when it began and when the last of it came.
    pub at_s: f64,
    pub last_s: f64,
    #[serde(skip)]
    grey: Vec<u8>,
    /// Pixels of the sent picture to one of these, each way.
    #[serde(skip)]
    step: usize,
    /// The row under way: its sums, and how many lines are in them.
    #[serde(skip)]
    row: (usize, Vec<u32>, u32),
    #[serde(skip)]
    parts: Vec<bool>,
    #[serde(skip)]
    came: Vec<bool>,
    #[serde(skip)]
    key: String,
}

impl Picture {
    /// Line `y` of the picture as sent.
    fn line(&mut self, y: usize, pixels: &[u8], really: bool) {
        if y >= self.sent_height {
            return;
        }
        let row = y / self.step;
        if self.row.0 != row || self.row.2 == 0 {
            self.row = (row, vec![0; self.width], 0);
        }
        for (s, c) in self.row.1.iter_mut().zip(pixels.chunks(self.step)) {
            *s += c.iter().map(|&v| v as u32).sum::<u32>() / c.len() as u32;
        }
        self.row.2 += 1;
        let n = self.row.2;
        for (g, s) in self.grey[row * self.width..].iter_mut().zip(&self.row.1) {
            *g = (s / n) as u8;
        }
        if really && !std::mem::replace(&mut self.came[y], true) {
            self.lines += 1;
        }
    }

    /// Its shades row by row.
    pub fn grey(&self) -> &[u8] {
        &self.grey
    }

    /// All but its pixels.
    pub fn about(&self) -> Picture {
        Picture {
            product: self.product.clone(),
            key: self.key.clone(),
            grey: Vec::new(),
            row: Default::default(),
            parts: Vec::new(),
            came: Vec::new(),
            ..*self
        }
    }
}

/// How many files of a kind came, and when the last one did.
#[derive(Clone, Debug, Serialize)]
pub struct Received {
    #[serde(flatten)]
    pub product: Product,
    pub files: u32,
    pub last_s: f64,
    /// Encrypted: only its name is known.
    pub locked: bool,
    /// A picture coded in a way that is not read here.
    pub unread: bool,
}

/// A text sent to everybody.
#[derive(Clone, Debug, Serialize)]
pub struct Text {
    pub name: String,
    pub text: String,
    pub at_s: f64,
}

/// What a file's data go into as they come.
enum Body {
    /// Nowhere: only the header was of use.
    None,
    /// Held until all of it is there.
    Held(Vec<u8>),
    /// Lines of picture `id` from line `from` on: each packet some of them whole when they are Rice's, else octets that run
    /// on. `before`, the last one drawn.
    Lines { id: u32, from: usize, at: usize, of: usize, columns: usize, rice: Option<(Rice, usize)>, held: Vec<u8>, before: Vec<u8> },
}

/// A file whose packets are coming.
struct Coming {
    count: u16,
    /// The start of the file, until its header is all there.
    head: Vec<u8>,
    header: Option<Header>,
    body: Body,
    /// Octets of a packet of the file's middle, and whether one was lost.
    packet: usize,
    torn: bool,
}

/// The files of a stream, from its packets.
#[derive(Default)]
pub struct Files {
    coming: BTreeMap<(u8, u16), Coming>,
    pub products: Vec<Received>,
    pub pictures: Vec<Picture>,
    pub texts: Vec<Text>,
    /// Packets whose CRC held, and those whose did not.
    pub packets: u32,
    pub broken: u32,
    next: u32,
}

impl Files {
    /// A packet of virtual channel `channel`, `now` seconds into the stream.
    pub fn packet(&mut self, channel: u8, p: &[u8], now: f64) {
        let apid = ((p[0] as u16 & 7) << 8) | p[1] as u16;
        // the packets that fill the time
        if apid == 0x7FF || p.len() < 8 {
            return;
        }
        let (body, sum) = p[6..].split_at(p.len() - 8);
        if crc_ccitt(body, 0xFFFF).to_be_bytes() != *sum {
            self.broken += 1;
            return;
        }
        self.packets += 1;
        let (place, count) = (p[2] >> 6, (u16_at(p, 2) & 0x3FFF) as u16);
        let key = (channel, apid);
        let first = place & 1 == 1;
        let mut body = body;
        if first {
            if let Some(old) = self.coming.remove(&key) {
                self.over(old, now);
            }
            let Some(file) = body.get(TRANSPORT..) else { return };
            body = file;
            self.coming.insert(key, Coming { count, head: Vec::new(), header: None, body: Body::None, packet: 0, torn: false });
        }
        let Some(mut f) = self.coming.remove(&key) else { return };
        if !first {
            let lost = (count.wrapping_sub(f.count).wrapping_sub(1) & 0x3FFF) as usize;
            if lost > 0 {
                f.torn = true;
                // the header itself is torn, or more is gone than a file has
                if f.header.is_none() || lost > 4000 {
                    return self.over(f, now);
                }
                self.gap(&mut f, lost);
            }
            f.count = count;
        }
        if f.header.is_some() {
            if place == 0 {
                f.packet = body.len();
            }
            self.more(&mut f, body, now);
        } else {
            f.head.extend_from_slice(body);
            match Header::read(&f.head) {
                None => {}
                Some(None) => return,
                Some(Some(h)) => {
                    let rest = f.head.split_off(h.length);
                    f.body = self.begin(&h, &rest, now);
                    f.header = Some(h);
                    if !rest.is_empty() {
                        self.more(&mut f, &rest, now);
                    }
                }
            }
        }
        if place >= 2 {
            self.over(f, now);
        } else {
            self.coming.insert(key, f);
        }
    }

    /// Counts the file, and finds what its data go into.
    fn begin(&mut self, h: &Header, start: &[u8], now: f64) -> Body {
        let (product, _) = Product::of(h);
        let known = |s: Size| s.columns > 0 && s.lines > 0;
        let size = h.size.filter(|&s| h.kind == 0 && known(s));
        let unread = h.coding.is_some_and(|c| c > 1) || size.is_some_and(|s| s.bits > 8 && h.coding != Some(1));
        self.count(product, h, unread, now);
        if h.locked || unread {
            return Body::None;
        }
        let Some(s) = size else {
            return if h.kind == 1 || h.kind == 2 || h.kind == 0 { Body::Held(Vec::new()) } else { Body::None };
        };
        // NOAA's own ways of coding, Elektro-L's JPEG, and either by how it begins
        let held = matches!(h.own, 5 | 10) || h.coding == Some(1) || start.starts_with(b"GIF8") || start.starts_with(&[0xFF, 0xD8]);
        if held || s.coded > 1 || (s.coded == 1 && h.product.is_none() && h.rice.is_none()) {
            return Body::Held(Vec::new());
        }
        let rice = (h.rice.is_some() || s.coded == 1).then(|| {
            let (block, lines) = h.rice.unwrap_or((16, 1));
            (Rice { bits: s.bits, block, line: s.columns }, lines.clamp(1, 255))
        });
        let (id, from) = self.picture(h, (s.columns, s.lines), now);
        Body::Lines { id, from, at: 0, of: s.lines, columns: s.columns, rice, held: Vec::new(), before: Vec::new() }
    }

    fn count(&mut self, product: Product, h: &Header, unread: bool, now: f64) {
        // what goes round a picture, and keys, are of no interest by themselves
        if h.kind >= 3 && h.product.is_none() || !product.has_name() {
            return;
        }
        if let Some(r) = self.products.iter_mut().find(|r| r.product == product) {
            (r.files, r.last_s) = (r.files + 1, now);
            return;
        }
        if self.products.len() < MOST_PRODUCTS {
            self.products.push(Received { product, files: 1, last_s: now, locked: h.locked, unread });
        }
    }

    /// The picture that a file of `size` is a part of, new or begun, and the line the part starts at.
    fn picture(&mut self, h: &Header, (columns, lines): (usize, usize), now: f64) -> (u32, usize) {
        let part = h.part.unwrap_or(Part { of: 1, ..Part::default() });
        let whole = part.whole.filter(|&(w, l)| w >= columns && l >= lines).unwrap_or((columns, lines * part.of));
        // segments of one height each stand where their number says; NOAA's say where, and Elektro-L's count from the first
        let from = if part.whole.is_some() || part.line > 0 { part.line } else { part.index * lines };
        let (product, time_ms) = Product::of(h);
        // what tells one from another of the same product: when it was taken, or NOAA's number for it
        let name = if part.of > 1 { String::new() } else { h.name.clone() };
        let key = format!("{product:?}|{time_ms:?}|{}|{whole:?}|{name}", part.picture);
        if let Some(p) = self.pictures.iter_mut().find(|p| p.key == key) {
            if p.open || !p.parts.get(part.index).copied().unwrap_or(false) {
                (p.open, p.last_s) = (true, now);
                return (p.id, from);
            }
            return (u32::MAX, from);
        }
        // the same product begun anew: the one before gets no more
        for p in self.pictures.iter_mut().filter(|p| p.product == product && p.sent_width == whole.0) {
            p.open = false;
        }
        let step = whole.0.max(whole.1).div_ceil(SIDE);
        let (width, height) = (whole.0.div_ceil(step), whole.1.div_ceil(step));
        self.next += 1;
        // none begins at the same time as another: the app tells them apart by it
        let at_s = self.pictures.last().map_or(now, |p| now.max(p.at_s + 0.001));
        self.pictures.push(Picture {
            id: self.next,
            product,
            time_ms,
            width,
            height,
            sent_width: whole.0,
            sent_height: whole.1,
            lines: 0,
            open: true,
            whole: false,
            at_s,
            last_s: now,
            grey: vec![0; width * height],
            step,
            row: (0, Vec::new(), 0),
            parts: vec![false; part.of + 1],
            came: vec![false; whole.1],
            key,
        });
        if self.pictures.len() > MOST_PICTURES {
            let old = self.pictures.iter().position(|p| !p.open).unwrap_or(0);
            self.pictures.remove(old);
        }
        (self.next, from)
    }

    /// `lost` packets did not come.
    fn gap(&mut self, f: &mut Coming, lost: usize) {
        let Coming { body: Body::Lines { id, from, at, of, columns, rice, held, before }, packet, .. } = f else { return };
        let gone = match rice {
            Some((_, lines)) => lost * *lines,
            // octets that run on: as many as the packets before had, whole lines of them
            None => {
                let octets = held.len() + lost * *packet;
                held.clear();
                held.resize(octets % *columns, before.last().copied().unwrap_or(0));
                octets / *columns
            }
        };
        let gone = gone.min(*of - *at);
        if let Some(p) = self.pictures.iter_mut().find(|p| p.id == *id) {
            for y in *at..*at + gone {
                p.line(*from + y, before, false);
            }
        }
        *at += gone;
    }

    fn more(&mut self, f: &mut Coming, data: &[u8], now: f64) {
        match &mut f.body {
            Body::None => {}
            Body::Held(held) => {
                // what comes after a gap would not read
                if !f.torn && held.len() + data.len() <= MOST_HELD {
                    held.extend_from_slice(data);
                }
            }
            Body::Lines { id, from, at, of, columns, rice, held, before } => {
                let Some(p) = self.pictures.iter_mut().find(|p| p.id == *id) else { return };
                p.last_s = now;
                let lines = match rice {
                    Some((r, n)) => r.decode(data, *n),
                    None => {
                        held.extend_from_slice(data);
                        let whole = held.len() / *columns * *columns;
                        held.drain(..whole).collect()
                    }
                };
                for l in lines.chunks_exact(*columns).take(*of - *at) {
                    p.line(*from + *at, l, true);
                    *at += 1;
                    before.clear();
                    before.extend_from_slice(l);
                }
                // a packet whose lines did not read keeps their place
                if let Some((_, n)) = rice.as_ref().filter(|r| lines.len() < r.1 * *columns) {
                    for _ in lines.len() / *columns..*n {
                        if at < of {
                            p.line(*from + *at, before, false);
                            *at += 1;
                        }
                    }
                }
            }
        }
    }

    /// A file's last packet came, or another file began in its place.
    fn over(&mut self, f: Coming, now: f64) {
        let Some(h) = f.header else { return };
        match f.body {
            Body::None => {}
            Body::Lines { id, .. } => self.part_over(id, h.part.map_or(0, |p| p.index), now),
            Body::Held(data) => self.open(&h, data, now),
        }
    }

    fn part_over(&mut self, id: u32, index: usize, now: f64) {
        let Some(p) = self.pictures.iter_mut().find(|p| p.id == id) else { return };
        if let Some(part) = p.parts.get_mut(index) {
            *part = true;
        }
        p.last_s = now;
        if p.parts.iter().filter(|&&x| x).count() >= p.parts.len() - 1 {
            (p.open, p.whole) = (false, p.lines == p.sent_height);
        }
    }

    /// A file that was held: a picture is drawn, a text kept.
    fn open(&mut self, h: &Header, data: Vec<u8>, now: f64) {
        let mut name = h.name.clone();
        let mut data = data;
        if let Some((n, d)) = inflate::unzip(&data, MOST_HELD) {
            (name, data) = (n, d);
        }
        let (size, rows, grey) = if let Some(g) = jpeg::decode(&data) {
            // the samples may be fewer bits than the file has room for
            let down = h.size.map(|s| s.bits.clamp(8, 16)).unwrap_or(g.precision).min(g.precision) - 8;
            ((g.width, g.height), g.rows, g.samples.iter().map(|&v| (v >> down).min(255) as u8).collect::<Vec<u8>>())
        } else if let Some(g) = gif::decode(&data) {
            ((g.width, g.height), g.height, g.grey)
        } else {
            if h.kind == 1 || h.kind == 2 {
                self.text(name, &data, now);
            }
            return;
        };
        // a chart that came as a text file or in an archive has no record of its size
        let h = Header { size: Some(Size { bits: 8, columns: size.0, lines: size.1, coded: 0 }), kind: 0, name, ..h.clone() };
        let (id, from) = self.picture(&h, size, now);
        if let Some(p) = self.pictures.iter_mut().find(|p| p.id == id) {
            for (y, l) in grey.chunks_exact(size.0).take(rows).enumerate() {
                p.line(from + y, l, true);
            }
        }
        self.part_over(id, h.part.map_or(0, |p| p.index), now);
    }

    fn text(&mut self, name: String, data: &[u8], now: f64) {
        let printable = data.iter().filter(|&&b| matches!(b, b'\n' | b'\r' | b'\t' | 0x20..=0x7E)).count();
        if data.is_empty() || printable * 10 < data.len() * 9 {
            return;
        }
        let text: String = data[..data.len().min(TEXT)].iter().filter(|&&b| matches!(b, b'\n' | 0x20..=0x7E)).map(|&b| b as char).collect();
        self.texts.push(Text { name, text: text.trim().to_string(), at_s: now });
        if self.texts.len() > MOST_TEXTS {
            self.texts.remove(0);
        }
    }

    /// Pictures that got nothing for long are over.
    pub fn tidy(&mut self, now: f64) {
        for p in self.pictures.iter_mut().filter(|p| p.open && now - p.last_s > GIVEN_UP_S) {
            p.open = false;
        }
    }

    /// The satellite most files are of: a GOES passes on some of the other's pictures too.
    pub fn satellite(&self) -> Option<String> {
        let mut votes: BTreeMap<&str, u32> = BTreeMap::new();
        for r in &self.products {
            if let Some(s) = &r.product.satellite {
                *votes.entry(s).or_default() += r.files;
            }
        }
        votes.into_iter().max_by_key(|v| v.1).map(|(s, _)| s.to_string())
    }
}

// ---------- synthesis (tests and the demo) ----------

/// The Earth as a made-up satellite sees it, with `size` pixels a side: a disk of land and sea in no real place under
/// fields of cloud, black space around it. `warm`: in the light of the ground's own warmth, else of the sun.
pub(crate) fn earth(size: usize, warm: bool, x: usize, y: usize) -> u8 {
    let half = size as f32 / 2.0;
    let (u, v) = ((x as f32 + 0.5 - half) / half / 0.97, (y as f32 + 0.5 - half) / half / 0.97);
    let r2 = u * u + v * v;
    if r2 >= 1.0 {
        return 0;
    }
    let z = (1.0 - r2).sqrt();
    // degrees around the middle of the disk
    let (lon, lat) = (u.atan2(z) * 57.3, v.asin() * 57.3);
    let shore = (lon * 0.071 + (lat * 0.06).sin() * 1.9).sin() + (lat * 0.047 + lon * 0.018).cos() * 0.9 + ((lon + 2.0 * lat) * 0.16).sin() * 0.22;
    let land = ((shore - 0.35) * 7.0).clamp(0.0, 1.0);
    let swirl = (lat * 0.11 + (lon * 0.05).sin() * 1.4).cos();
    let cloud = ((lon * 0.17 + swirl * 2.2).sin() * (lat * 0.21 + (lon * 0.09).cos() * 1.3).sin() + ((lon - 1.7 * lat) * 0.43).sin() * 0.28 + ((lon * 0.8 + lat) * 1.1).cos() * 0.13 - 0.18)
        .clamp(0.0, 1.0)
        .sqrt();
    let (sea, ground, top) = if warm { (78.0, 58.0, 225.0) } else { (22.0, 88.0, 240.0) };
    let v = (sea + (ground - sea) * land) * (1.0 - cloud) + top * cloud;
    // the sun from one side, or the longer way through the air at the rim
    let light = if warm { 0.8 + 0.2 * z } else { (0.35 + 0.65 * z + 0.25 * u).clamp(0.0, 1.0) };
    (v * light) as u8
}

/// A header record.
fn record(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut r = vec![kind];
    r.extend((body.len() as u16 + 3).to_be_bytes());
    r.extend(body);
    r
}

/// A file of `kind` with these records and `bits` of data, but for the data.
pub(crate) fn header(kind: u8, records: &[Vec<u8>], bits: u64) -> Vec<u8> {
    let records = records.concat();
    let mut h = vec![0, 0, 16, kind];
    h.extend((16 + records.len() as u32).to_be_bytes());
    h.extend(bits.to_be_bytes());
    h.extend(records);
    h
}

/// A file as packets of application `apid`: its header and the start of its data in the first, the rest in pieces.
/// `count` goes on from file to file.
pub(crate) fn packets(apid: u16, header: &[u8], pieces: &[Vec<u8>], count: &mut u16) -> Vec<Vec<u8>> {
    let whole = header.len() + pieces.iter().map(Vec::len).sum::<usize>();
    let mut first = vec![0, 1];
    first.extend((8 * whole as u64).to_be_bytes());
    first.extend(header);
    let bodies: Vec<&[u8]> = std::iter::once(&first[..]).chain(pieces.iter().map(|p| &p[..])).collect();
    bodies.iter().enumerate().map(|(i, b)| {
        let place = match (i == 0, i + 1 == bodies.len()) {
            (true, true) => 3,
            (true, false) => 1,
            (false, true) => 2,
            _ => 0,
        };
        let len = b.len() + 1;
        let mut p = vec![(apid >> 8) as u8, apid as u8, place << 6 | (*count >> 8) as u8, *count as u8, (len >> 8) as u8, len as u8];
        p.extend_from_slice(b);
        p.extend(crc_ccitt(b, 0xFFFF).to_be_bytes());
        *count = (*count + 1) & 0x3FFF;
        p
    }).collect()
}

/// Octets in the longest pieces, as the satellites cut them.
fn cut(data: &[u8]) -> Vec<Vec<u8>> {
    data.chunks(8190).map(<[u8]>::to_vec).collect()
}

/// Which of GOES-R's pictures: the channel, the number of the picture, its size, and one of how many segments.
#[derive(Clone, Copy)]
pub(crate) struct Shot {
    pub channel: u8,
    pub number: u16,
    pub size: usize,
    pub segment: usize,
    pub of: usize,
    /// A mesoscale sector instead of the disk.
    pub sector: Option<u8>,
}

/// The time in a GOES file's name, of a made-up day: the 100th of 2020, noon and the number of the picture in minutes.
fn taken(number: u16) -> String {
    format!("2020100{:02}{:02}203", 12 + number / 60 % 12, number % 60)
}

/// A segment of a picture of the made-up Earth as GOES-R sends it, a line to a packet.
pub(crate) fn goes_picture(s: Shot, count: &mut u16) -> Vec<Vec<u8>> {
    let lines = s.size / s.of;
    let from = s.segment * lines;
    let region = s.sector.map_or("F".to_string(), |n| format!("M{n}"));
    let name = format!("OR_ABI-L2-CMIP{region}-M6C{:02}_G19_s{}_e{}_c{}_{:03}.lrit", s.channel, taken(s.number), taken(s.number + 9), taken(s.number + 9), s.segment);
    let mut part = Vec::new();
    for v in [s.number as usize, s.segment, 0, from, s.of, s.size, s.size] {
        part.extend((v as u16).to_be_bytes());
    }
    let h = header(0, &[
        record(1, &[8, (s.size >> 8) as u8, s.size as u8, (lines >> 8) as u8, lines as u8, 1]),
        record(4, name.as_bytes()),
        record(6, b"Satellite = G19;Instrument = ABI;Segmented = yes"),
        record(128, &part),
        record(129, &[b'N', b'O', b'A', b'A', 0, 19, 0, s.channel, 0, 0, 1]),
        record(131, &[0, 49, 16, 1]),
    ], (8 * s.size * lines) as u64);
    let rice = Rice { bits: 8, block: 16, line: s.size };
    // a sector is a piece of the disk, nearer
    let view = |x: usize, y: usize| if s.sector.is_some() { earth(4 * s.size, s.channel > 6, s.size + x, s.size + y) } else { earth(s.size, s.channel > 6, x, y) };
    let coded: Vec<Vec<u8>> = (from..from + lines).map(|y| rice.encode(&(0..s.size).map(|x| view(x, y)).collect::<Vec<u8>>())).collect();
    packets(s.channel as u16, &h, &coded, count)
}

/// A text of EMWIN as GOES-R sends it.
pub(crate) fn emwin_text(number: u16, text: &str, count: &mut u16) -> Vec<Vec<u8>> {
    let name = format!("A_FXXX01KWBC101200_C_KWIN_202004101200{:02}_{number:06}-2-MADEUPUS.TXT", number % 60);
    let h = header(2, &[record(4, name.as_bytes()), record(129, &[b'N', b'O', b'A', b'A', 0, 9, 0, 0, 0, 0, 0])], 8 * text.len() as u64);
    packets(300, &h, &cut(text.as_bytes()), count)
}

/// A segment of Elektro-L's picture of the made-up Earth, `across` pixels a side in all, as its LRIT sends it.
pub(crate) fn elektro_picture(across: usize, segment: usize, of: usize, count: &mut u16) -> Vec<Vec<u8>> {
    let lines = across / of;
    let name = format!("L-000-GOMS9_-GOMS9_4_____-10_7_000E-{:06}___-202004101200-C_", segment + 1);
    let pixels: Vec<u8> = (0..across * lines).map(|i| earth(across, true, i % across, segment * lines + i / across)).collect();
    let data = jpeg::file(across, &pixels, 60);
    let h = header(0, &[
        record(1, &[8, (across >> 8) as u8, across as u8, (lines >> 8) as u8, lines as u8, 2]),
        record(4, name.as_bytes()),
        record(128, &[0x4A, 0x40, 9, 0, segment as u8 + 1, 0, 1, 0, of as u8, 1]),
    ], 8 * data.len() as u64);
    packets(0, &h, &cut(&data), count)
}

/// A piece of a picture that GK-2A sends encrypted.
pub(crate) fn locked_picture(count: &mut u16) -> Vec<Vec<u8>> {
    let h = header(0, &[
        record(1, &[8, 0x08, 0x98, 0, 220, 0]),
        record(4, b"IMG_FD_073_IR105_20200410_120000_01.lrit"),
        record(7, &[0, 0, 0, 7]),
        record(128, &[1, 10, 0, 1]),
    ], 8 * 2200 * 220);
    let mut g = crate::voice::Lcg(6);
    let data: Vec<u8> = (0..60_000).map(|_| ((g.next() + 0.5) * 255.9) as u8).collect();
    packets(0, &h, &cut(&data), count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(files: &mut Files, packets: &[Vec<u8>]) {
        packets.iter().for_each(|p| files.packet(1, p, 0.0));
    }

    #[test]
    fn a_picture_at_full_size_is_kept_smaller() {
        // as large as GOES's infrared disk; two of its segments, the second first
        let (mut files, mut count) = (Files::default(), 0);
        for segment in [5, 4] {
            given(&mut files, &goes_picture(Shot { channel: 13, number: 1, size: 5424, segment, of: 8, sector: None }, &mut count));
        }
        let p = &files.pictures[0];
        assert_eq!((files.pictures.len(), p.sent_width, p.width, p.height, p.lines, p.whole), (1, 5424, 1808, 1808, 1356, false));
        // each point is the middle of what it stands for, give or take the noise of averaging
        let grey = p.grey();
        for (x, y) in [(904, 1000), (300, 1100), (1500, 1300)] {
            let (got, want) = (grey[y * 1808 + x] as i32, earth(5424, true, 3 * x + 1, 3 * y + 1) as i32);
            assert!((got - want).abs() < 12, "{x} {y}: {got}, not {want}");
        }
        assert!(grey[..800 * 1808].iter().all(|&g| g == 0));
    }

    #[test]
    fn names_say_what_a_file_is() {
        let of = |name: &str| Product::of(&Header { name: name.into(), ..Header::default() });
        let (p, t) = of("OR_ABI-L2-CMIPF-M6C13_G19_s20203661200203_e20203661209523_c20203661209578.lrit");
        assert_eq!((p.code.as_str(), p.region, p.channel, p.um, p.satellite.as_deref()), ("CMIP", Some("disk"), Some(13), Some(10.3), Some("GOES-19")));
        // the last day of a leap year
        assert_eq!(t, Some(1_609_416_020_000.0));
        let (p, _) = of("OR_ABI-L2-CMIPM2-M6C02_G18_s20201001200203_e2_c2.lrit");
        assert_eq!((p.region, p.sector, p.channel, p.satellite.as_deref()), (Some("mesoscale"), Some(2), Some(2), Some("GOES-18")));
        let (p, _) = of("OR_ABI-L2-ACHTF-M6_G19_s20201001200203_e2_c2.lrit");
        assert_eq!((p.code.as_str(), p.region, p.channel), ("ACHT", Some("disk"), None));
        let (p, t) = of("L-000-GOMS3_-GOMS3_4_____-03_8_346E-000004___-202012311200-C_");
        assert_eq!((p.satellite.as_deref(), p.channel, p.um, p.region), (Some("Elektro-L No. 3"), Some(4), Some(3.8), Some("disk")));
        assert_eq!(t, Some(1_609_416_000_000.0));
        let (p, t) = of("IMG_FD_143_VI006_20201231_120000_01.lrit");
        assert_eq!((p.satellite.as_deref(), p.um, p.region, p.code.as_str(), t), (Some("GK-2A"), Some(0.6), Some("disk"), "VI006", Some(1_609_416_000_000.0)));
        let (p, t) = of("USNO_CHART_20201231120000_17.gif");
        assert_eq!((p.code.as_str(), t), ("USNO_CHART_17", None));
        assert_eq!(iso("2020-12-31T12:00:00.0Z"), Some(1_609_416_000_000.0));
        assert_eq!((stamp("20201331120000"), stamp("2020")), (None, None));
    }

    /// The mean difference between a kept picture and the made-up Earth, reduced as it was.
    fn off(p: &Picture, warm: bool, view: impl Fn(usize, usize) -> (usize, usize, usize)) -> f64 {
        let mut sum = 0.0;
        let mut n = 0;
        for y in (0..p.height).step_by(7) {
            for x in (0..p.width).step_by(5) {
                let (size, a, b) = view(x * p.step + p.step / 2, y * p.step + p.step / 2);
                sum += (p.grey[y * p.width + x] as f64 - earth(size, warm, a, b) as f64).abs();
                n += 1;
            }
        }
        sum / n as f64
    }

    #[test]
    fn a_picture_comes_together_from_its_segments() {
        let mut files = Files::default();
        let mut count = 16_000;
        let shot = |segment| Shot { channel: 13, number: 7, size: 2712, segment, of: 8, sector: None };
        // the segments in any order, with a text between them
        for s in [1, 0, 3, 2, 4, 5, 6] {
            given(&mut files, &goes_picture(shot(s), &mut count));
        }
        given(&mut files, &emwin_text(3, "A MADE-UP FORECAST\r\nFOR NOWHERE", &mut count));
        let p = &files.pictures[0];
        assert_eq!((files.pictures.len(), p.width, p.sent_height, p.lines, p.open, p.whole), (1, 1356, 2712, 2712 / 8 * 7, true, false));
        given(&mut files, &goes_picture(shot(7), &mut count));
        let p = &files.pictures[0];
        assert_eq!((p.lines, p.open, p.whole, p.product.channel), (2712, false, true, Some(13)));
        assert!(off(p, true, |x, y| (2712, x, y)) < 1.0);
        assert_eq!(files.broken, 0);
        assert_eq!(files.texts[0].text, "A MADE-UP FORECAST\nFOR NOWHERE");
        assert_eq!(files.products.iter().map(|r| (r.product.code.as_str(), r.product.kind, r.files)).collect::<Vec<_>>(), [("CMIP", "picture", 8), ("EMWIN", "text", 1)]);
        assert_eq!(files.satellite().as_deref(), Some("GOES-19"));
        // sent again, it stays as it is; the next one is another
        given(&mut files, &goes_picture(shot(7), &mut count));
        assert_eq!((files.pictures.len(), files.pictures[0].whole), (1, true));
        given(&mut files, &goes_picture(Shot { number: 17, ..shot(0) }, &mut count));
        assert_eq!(files.pictures.len(), 2);
    }

    #[test]
    fn lost_and_broken_packets_leave_the_rest_in_place() {
        let shot = Shot { channel: 2, number: 1, size: 1000, segment: 0, of: 1, sector: Some(1) };
        let sent = goes_picture(shot, &mut 5);
        let mut files = Files::default();
        for (i, p) in sent.iter().enumerate() {
            let mut p = p.clone();
            // twenty lines lost, and one that a wrong octet spoils
            if (400..420).contains(&i) {
                continue;
            }
            if i == 700 {
                p[20] ^= 4;
            }
            files.packet(1, &p, 0.0);
        }
        let p = &files.pictures[0];
        assert_eq!((files.broken, p.lines, p.open, p.whole), (1, 979, false, false));
        assert!(off(p, false, |x, y| (4000, 1000 + x, 1000 + y)) < 2.0);
        let row = |y: usize| &p.grey[y * 1000..(y + 1) * 1000];
        assert!(row(405) == row(398) && row(699) == row(698) && row(420) != row(419));
        // the first packet lost: nothing of the file is known
        let mut files = Files::default();
        given(&mut files, &sent[1..]);
        assert!(files.pictures.is_empty() && files.products.is_empty());
    }

    #[test]
    fn jpeg_segments_of_elektro() {
        let mut files = Files::default();
        let mut count = 0;
        (0..5).for_each(|s| given(&mut files, &elektro_picture(696, s, 6, &mut count)));
        // the last one broken off in the middle
        let last = elektro_picture(696, 5, 6, &mut count);
        assert!(last.len() >= 2);
        given(&mut files, &last);
        let p = &files.pictures[0];
        assert_eq!((p.width, p.height, p.lines, p.whole, p.product.satellite.as_deref()), (696, 696, 696, true, Some("Elektro-L No. 9")));
        assert!(off(p, true, |x, y| (696, x, y)) < 4.0);
    }

    #[test]
    fn what_is_encrypted_stays_closed() {
        let mut files = Files::default();
        given(&mut files, &locked_picture(&mut 3));
        assert!(files.pictures.is_empty() && files.texts.is_empty());
        assert_eq!(files.products.len(), 1);
        assert!(files.products[0].locked && files.satellite().as_deref() == Some("GK-2A"));
        // wavelets: named, not drawn
        let h = header(0, &[
            record(1, &[10, 0x15, 0xC0, 1, 0xD0, 2]),
            record(4, b"H-000-GOMS9_-GOMS9_4_____-10_7_000E-000001___-202004101200-C_"),
            record(128, &[0x4A, 0x40, 9, 0, 1, 0, 1, 0, 12, 3]),
        ], 0);
        given(&mut files, &packets(0, &h, &[vec![1; 3000]], &mut 0));
        assert!(files.pictures.is_empty() && files.products[1].unread && !files.products[1].locked);
    }

    #[test]
    fn nonsense_does_no_harm() {
        let mut g = crate::voice::Lcg(12);
        let mut byte = || ((g.next() + 0.5) * 255.9) as u8;
        let mut files = Files::default();
        let shot = Shot { channel: 2, number: 1, size: 500, segment: 0, of: 1, sector: Some(1) };
        for round in 0..300u16 {
            // a sound packet, but for some octets of the file's header
            let mut p = goes_picture(shot, &mut { round })[(round % 3) as usize].clone();
            for _ in 0..round % 9 {
                let at = 16 + byte() as usize % 200;
                if at < p.len() - 2 {
                    p[at] = byte();
                }
            }
            let end = p.len() - 2;
            let sum = crc_ccitt(&p[6..end], 0xFFFF).to_be_bytes();
            p[end..].copy_from_slice(&sum);
            files.packet(1, &p, round as f64);
        }
        assert!(files.pictures.len() <= MOST_PICTURES);
    }
}
