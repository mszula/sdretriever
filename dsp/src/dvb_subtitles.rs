//! DVB subtitles (ETSI EN 300 743): pictures of text that lie over a programme's picture, sent as run-lengths of the
//! entries of a colour table. A display set is a page of regions, their colours and the objects in them; the next one takes
//! its place, and an empty one takes it off. Objects coded as characters or as compressed blocks (since 2018, for UHD) are
//! left out: the first need a table that the standard leaves to broadcasters, and nobody seems to send the second yet.

use std::collections::BTreeMap;

use crate::mpeg2::Bits;
use crate::tv::Pes;

/// A part of the screen with something in it, four bytes a pixel (red, green, blue, opacity).
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// What is to be seen from a time on, until the next one.
#[derive(Clone, Debug)]
pub struct Cue {
    /// In µs of the programme's clock.
    pub at: Option<i64>,
    /// Off by itself after this long, should the next one be lost.
    pub for_us: i64,
    /// The screen its places are counted on.
    pub screen: (usize, usize),
    /// Empty: the last one goes.
    pub areas: Vec<Area>,
}

/// Colours for codes of two, four and eight bits (clause 10).
struct Colours([Vec<[u8; 4]>; 3]);

impl Default for Colours {
    fn default() -> Self {
        // red is the lowest bit
        let mix = |code: usize, full: f32| std::array::from_fn::<f32, 3, _>(|i| (code >> i & 1) as f32 * full);
        let rgb = |c: [f32; 3], opacity: f32| [c[0], c[1], c[2], opacity].map(|v| (v * 255.0).round() as u8);
        let two = vec![[0; 4], [255; 4], [0, 0, 0, 255], [128, 128, 128, 255]];
        let four = (0..16).map(|c| if c == 0 { [0; 4] } else { rgb(mix(c, if c & 8 == 0 { 1.0 } else { 0.5 }), 1.0) }).collect();
        let eight = (0..256).map(|c| {
            let (low, high) = (mix(c, 1.0 / 3.0), mix(c >> 4, 2.0 / 3.0));
            let both: [f32; 3] = std::array::from_fn(|i| low[i] + high[i]);
            match (c & 0x80 != 0, c & 8 != 0) {
                (false, false) if c == 0 => [0; 4],
                (false, false) if c < 8 => rgb(mix(c, 1.0), 0.25),
                (false, false) => rgb(both, 1.0),
                (false, true) => rgb(both, 0.5),
                (true, false) => rgb(both.map(|v| v / 2.0 + 0.5), 1.0),
                (true, true) => rgb(both.map(|v| v / 2.0), 1.0),
            }
        });
        Colours([two, four, eight.collect()])
    }
}

fn rgba(y: u8, cr: u8, cb: u8, t: u8) -> [u8; 4] {
    if y == 0 {
        return [0; 4];
    }
    let (y, cr, cb) = (1.164 * (y as f32 - 16.0), cr as f32 - 128.0, cb as f32 - 128.0);
    [y + 1.596 * cr, y - 0.813 * cr - 0.392 * cb, y + 2.017 * cb, 255.0 - t as f32].map(|v| v.round().clamp(0.0, 255.0) as u8)
}

struct Region {
    width: usize,
    height: usize,
    /// 0 for codes of two bits, 1 of four, 2 of eight.
    depth: usize,
    colours: u8,
    codes: Vec<u8>,
    /// Which objects go where.
    objects: Vec<(u16, usize, usize)>,
}

/// More pixels than any screen has: a length gone wrong.
const TOO_MANY: usize = 4096 * 2304;

/// One subtitle service: a language of one programme.
pub struct Subtitles {
    pub pid: u16,
    /// Its own page, and the one with what it shares with others.
    pages: [u16; 2],
    pes: Pes,
    screen: (usize, usize),
    corner: (usize, usize),
    regions: BTreeMap<u8, Region>,
    colours: BTreeMap<u8, Colours>,
    /// The regions shown and where, once the page of this display set has come, and its time-out in seconds.
    page: Option<(Vec<(u8, usize, usize)>, u8)>,
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some((*b.get(at)? as usize) << 8 | *b.get(at + 1)? as usize)
}

impl Subtitles {
    pub fn new(pid: u16, page: u16, shared: u16) -> Subtitles {
        Subtitles { pid, pages: [page, shared], pes: Pes::default(), screen: (720, 576), corner: (0, 0), regions: BTreeMap::new(), colours: BTreeMap::new(), page: None }
    }

    /// TS packets of the multiplex; `now`: about where the programme is, in µs of its clock.
    pub fn push(&mut self, packets: &[u8], now: Option<i64>, out: &mut Vec<Cue>) {
        for p in crate::tv::pes_of(&mut self.pes, self.pid, packets) {
            let at = p.pts.map(|t| crate::tv::us_near(t, now)).or(now);
            let Some(mut b) = p.data.strip_prefix(&[0x20, 0x00]) else { continue };
            while let [0x0F, kind, page_high, page_low, len_high, len_low, rest @ ..] = b {
                let len = (*len_high as usize) << 8 | *len_low as usize;
                let Some(body) = rest.get(..len) else { break };
                if self.pages.contains(&((*page_high as u16) << 8 | *page_low as u16)) {
                    self.segment(*kind, body);
                    if *kind == 0x80 {
                        out.extend(self.cue(at));
                    }
                }
                b = &rest[len..];
            }
            // an end that never came: a display set doesn't go on in another packet
            out.extend(self.cue(at));
        }
    }

    fn segment(&mut self, kind: u8, b: &[u8]) -> Option<()> {
        match kind {
            // where the page is
            0x10 => {
                let state = b.get(1)? >> 2 & 3;
                if state == 1 || state == 2 {
                    // everything that is needed comes again
                    self.regions.clear();
                    self.colours.clear();
                }
                let shown = b[2..].chunks_exact(6).filter_map(|r| Some((r[0], u16_at(r, 2)?, u16_at(r, 4)?))).collect();
                self.page = Some((shown, b[0]));
            }
            0x11 => {
                let (width, height) = (u16_at(b, 2)?, u16_at(b, 4)?);
                let (depth, colours) = (b.get(6)? >> 2 & 7, *b.get(7)?);
                if !(1..=3).contains(&depth) || width == 0 || height == 0 || width * height > TOO_MANY {
                    return None;
                }
                let depth = depth as usize - 1;
                let ground = [b.get(9)? >> 2 & 3, b[9] >> 4, b[8]][depth];
                let r = self.regions.entry(b[0]).or_insert(Region { width: 0, height: 0, depth, colours, codes: Vec::new(), objects: Vec::new() });
                if (r.width, r.height, r.depth) != (width, height, depth) || b[1] & 8 != 0 {
                    (r.width, r.height, r.depth) = (width, height, depth);
                    r.codes = vec![if b[1] & 8 != 0 { ground } else { 0 }; width * height];
                }
                r.colours = colours;
                r.objects.clear();
                let mut at = 10;
                while let Some(o) = b.get(at..at + 6) {
                    r.objects.push((u16_at(o, 0)? as u16, u16_at(o, 2)? & 0xFFF, u16_at(o, 4)? & 0xFFF));
                    // characters have two colours more
                    at += if matches!(o[2] >> 6, 1 | 2) { 8 } else { 6 };
                }
            }
            0x12 => {
                let Colours(tables) = self.colours.entry(*b.first()?).or_default();
                let mut at = 2;
                while let Some(&[entry, flags]) = b.get(at..at + 2) {
                    let v = b.get(at + 2..)?;
                    let colour = if flags & 1 != 0 {
                        at += 6;
                        rgba(*v.first()?, *v.get(1)?, *v.get(2)?, *v.get(3)?)
                    } else {
                        at += 4;
                        let v = u16_at(v, 0)?;
                        rgba((v >> 8) as u8 & 0xFC, (v >> 2) as u8 & 0xF0, (v << 2) as u8 & 0xF0, (v << 6) as u8)
                    };
                    for (table, bit) in tables.iter_mut().zip([0x80, 0x40, 0x20]) {
                        if let Some(c) = table.get_mut(entry as usize).filter(|_| flags & bit != 0) {
                            *c = colour;
                        }
                    }
                }
            }
            0x13 => {
                let id = u16_at(b, 0)? as u16;
                let flags = *b.get(2)?;
                if flags >> 2 & 3 != 0 {
                    return None; // characters, or compressed
                }
                let (top, bottom) = (u16_at(b, 3)?, u16_at(b, 5)?);
                let top = b.get(7..7 + top)?;
                let bottom = if bottom == 0 { top } else { b.get(7 + top.len()..)?.get(..bottom)? };
                for r in self.regions.values_mut() {
                    for i in 0..r.objects.len() {
                        let (o, x, y) = r.objects[i];
                        if o == id {
                            r.draw(top, x, y, flags & 2 != 0);
                            r.draw(bottom, x, y + 1, flags & 2 != 0);
                        }
                    }
                }
            }
            // how large the screen is, where it isn't that of standard definition
            0x14 => {
                self.screen = (u16_at(b, 1)? + 1, u16_at(b, 3)? + 1);
                self.corner = if b[0] & 8 != 0 { (u16_at(b, 5)?, u16_at(b, 9)?) } else { (0, 0) };
            }
            _ => {}
        }
        Some(())
    }

    /// The display set that is complete, as it is to be seen.
    fn cue(&mut self, at: Option<i64>) -> Option<Cue> {
        let (shown, seconds) = self.page.take()?;
        let areas = shown.iter().filter_map(|&(id, x, y)| {
            let r = self.regions.get(&id)?;
            let table = &self.colours.entry(r.colours).or_default().0[r.depth];
            let rgba: Vec<u8> = r.codes.iter().flat_map(|&c| table[c as usize]).collect();
            Some(Area { x: x + self.corner.0, y: y + self.corner.1, width: r.width, height: r.height, rgba })
        });
        Some(Cue { at, for_us: seconds as i64 * 1_000_000, areas: areas.collect(), screen: self.screen })
    }
}

impl Region {
    /// Every other line of an object from (x, y) on (clause 7.2.5).
    fn draw(&mut self, b: &[u8], x: usize, y: usize, holes: bool) {
        let (mut col, mut row, mut at) = (x, y, 0);
        let mut to_four: [u8; 4] = [0, 7, 8, 15];
        let mut two_to_eight: [u8; 4] = [0, 0x77, 0x88, 0xFF];
        let mut four_to_eight: [u8; 16] = std::array::from_fn(|i| i as u8 * 0x11);
        while at < b.len() {
            let kind = b[at];
            at += 1;
            let mut bits = Bits::new(&b[at..]);
            match kind {
                0x10..=0x12 => {
                    let depth = kind as usize - 0x10;
                    while let Some((run, code)) = [two, four, eight][depth](&mut bits) {
                        let code = match (depth, self.depth) {
                            (0, 1) => to_four[code as usize],
                            (0, 2) => two_to_eight[code as usize],
                            (1, 2) => four_to_eight[code as usize],
                            (d, own) if d <= own => code,
                            _ => return, // finer than the region
                        };
                        if row < self.height && !(holes && code == 1) {
                            let line = &mut self.codes[row * self.width..][..self.width];
                            line[col.min(self.width)..(col + run).min(self.width)].fill(code);
                        }
                        col += run;
                    }
                    bits.at = bits.at.next_multiple_of(8);
                }
                0x20 => to_four = std::array::from_fn(|_| bits.take(4) as u8),
                0x21 => two_to_eight = std::array::from_fn(|_| bits.take(8) as u8),
                0x22 => four_to_eight = std::array::from_fn(|_| bits.take(8) as u8),
                0xF0 => (col, row) = (x, row + 2),
                _ => return,
            }
            at += bits.at / 8;
        }
    }
}

/// The next run of a line, how long and of what code, until the string ends. Past the last byte there are zeros, which
/// end it too.
fn two(b: &mut Bits) -> Option<(usize, u8)> {
    let code = b.take(2) as u8;
    if code != 0 {
        return Some((1, code));
    }
    if b.flag() {
        let run = b.take(3) as usize + 3;
        return Some((run, b.take(2) as u8));
    }
    if b.flag() {
        return Some((1, 0));
    }
    let (long, more) = match b.take(2) {
        0 => return None,
        1 => return Some((2, 0)),
        2 => (4, 12),
        _ => (8, 29),
    };
    let run = b.take(long) as usize + more;
    Some((run, b.take(2) as u8))
}

fn four(b: &mut Bits) -> Option<(usize, u8)> {
    let code = b.take(4) as u8;
    if code != 0 {
        return Some((1, code));
    }
    if !b.flag() {
        let run = b.take(3) as usize;
        return (run != 0).then_some((run + 2, 0));
    }
    let (long, more) = if !b.flag() {
        (2, 4)
    } else {
        match b.take(2) {
            0 => return Some((1, 0)),
            1 => return Some((2, 0)),
            2 => (4, 9),
            _ => (8, 25),
        }
    };
    let run = b.take(long) as usize + more;
    Some((run, b.take(4) as u8))
}

fn eight(b: &mut Bits) -> Option<(usize, u8)> {
    let code = b.take(8) as u8;
    if code != 0 {
        return Some((1, code));
    }
    let coloured = b.flag();
    let run = b.take(7) as usize;
    if coloured {
        return Some((run, b.take(8) as u8));
    }
    (run != 0).then_some((run, 0))
}

/// Subtitles made up, for tests and the demo.
pub mod synth {
    /// A region of a display set: codes of `depth` bits, line by line.
    #[derive(Clone)]
    pub struct Region {
        pub x: u16,
        pub y: u16,
        pub width: usize,
        pub depth: u32,
        pub codes: Vec<u8>,
    }

    struct Out(Vec<u8>, u32);

    impl Out {
        fn put(&mut self, bits: u32, v: u32) {
            for i in (0..bits).rev() {
                if self.1 == 0 {
                    self.0.push(0);
                }
                *self.0.last_mut().unwrap() |= ((v >> i & 1) as u8) << (7 - self.1);
                self.1 = (self.1 + 1) & 7;
            }
        }
    }

    /// A line in the shortest codes there are for each run.
    fn line(codes: &[u8], depth: u32) -> Vec<u8> {
        let mut o = Out(vec![match depth { 2 => 0x10, 4 => 0x11, _ => 0x12 }], 0);
        for run in codes.chunk_by(|a, b| a == b) {
            let (c, mut n) = (run[0] as u32, run.len() as u32);
            while n > 0 {
                let took = match (depth, n) {
                    (2, 29..) => { let k = n.min(284); o.put(6, 0b000011); o.put(8, k - 29); o.put(2, c); k }
                    (2, 12..) => { let k = n.min(27); o.put(6, 0b000010); o.put(4, k - 12); o.put(2, c); k }
                    (2, 3..) => { let k = n.min(10); o.put(3, 0b001); o.put(3, k - 3); o.put(2, c); k }
                    (2, 2) if c == 0 => { o.put(6, 0b000001); 2 }
                    (2, _) if c == 0 => { o.put(4, 0b0001); 1 }
                    (4, 25..) => { let k = n.min(280); o.put(8, 0x0F); o.put(8, k - 25); o.put(4, c); k }
                    (4, 9..) => { let k = n.min(24); o.put(8, 0x0E); o.put(4, k - 9); o.put(4, c); k }
                    (4, 3..) if c == 0 => { let k = n.min(9); o.put(5, 0); o.put(3, k - 2); k }
                    (4, 4..) => { let k = n.min(7); o.put(6, 0b000010); o.put(2, k - 4); o.put(4, c); k }
                    (4, 2) if c == 0 => { o.put(8, 0x0D); 2 }
                    (4, _) if c == 0 => { o.put(8, 0x0C); 1 }
                    (8, _) if c == 0 => { let k = n.min(127); o.put(8, 0); o.put(8, k); k }
                    (8, 3..) => { let k = n.min(127); o.put(8, 0); o.put(8, 0x80 | k); o.put(8, c); k }
                    _ => { o.put(depth, c); 1 }
                };
                n -= took;
            }
        }
        // the string's end, and to a whole byte
        o.put(match depth { 2 => 6, 4 => 8, _ => 16 }, 0);
        o.0.push(0xF0);
        o.0
    }

    /// A display set as the contents of a PES packet: regions with their colours (red, green, blue, opacity), none to
    /// take the last one off.
    pub fn display_set(page: u16, version: u8, screen: (u16, u16), regions: &[Region], colours: &[[u8; 4]]) -> Vec<u8> {
        let mut out = vec![0x20, 0x00];
        let mut segment = |kind: u8, body: &[u8]| {
            out.extend([0x0F, kind]);
            out.extend(page.to_be_bytes());
            out.extend((body.len() as u16).to_be_bytes());
            out.extend(body);
        };
        let v = version << 4;
        let two = |v: u16| v.to_be_bytes();
        segment(0x14, &[&[v][..], &two(screen.0 - 1), &two(screen.1 - 1)].concat());
        let list: Vec<u8> = regions.iter().enumerate().flat_map(|(i, r)| [&[i as u8, 0][..], &two(r.x), &two(r.y)].concat()).collect();
        // new pages each time, off by themselves after ten seconds
        segment(0x10, &[&[10, v | 2 << 2][..], &list].concat());
        for (i, r) in regions.iter().enumerate() {
            let depth = r.depth.trailing_zeros() as u8;
            let height = (r.codes.len() / r.width) as u16;
            let object = [0, i as u8, 0, 0, 0, 0];
            segment(0x11, &[&[i as u8, v | 8][..], &two(r.width as u16), &two(height), &[depth << 5 | depth << 2, 0, 0, 0], &object].concat());
        }
        for depth in [2, 4, 8].into_iter().filter(|d| regions.iter().any(|r| r.depth == *d)) {
            let flag = 0x80 >> (depth.trailing_zeros() - 1);
            let entries: Vec<u8> = colours.iter().enumerate().flat_map(|(i, c)| {
                let [r, g, b] = [c[0], c[1], c[2]].map(f32::from);
                let y = 16.0 + 0.257 * r + 0.504 * g + 0.098 * b;
                let (cb, cr) = (128.0 - 0.148 * r - 0.291 * g + 0.439 * b, 128.0 + 0.439 * r - 0.368 * g - 0.071 * b);
                let y = if c[3] == 0 { 0.0 } else { y };
                [i as u8, flag | 1, y.round() as u8, cr.round() as u8, cb.round() as u8, 255 - c[3]]
            }).collect();
            segment(0x12, &[&[0, v][..], &entries].concat());
        }
        for (i, r) in regions.iter().enumerate() {
            let field = |first: usize| r.codes.chunks(r.width).skip(first).step_by(2).flat_map(|l| line(l, r.depth)).collect::<Vec<u8>>();
            let (top, bottom) = (field(0), field(1));
            segment(0x13, &[&[0, i as u8, v][..], &two(top.len() as u16), &two(bottom.len() as u16), &top, &bottom].concat());
        }
        segment(0x80, &[]);
        out.push(0xFF);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::synth::display_set;
    use super::*;
    use crate::tv::synth::{audio_pes, packetize};

    fn receive(s: &mut Subtitles, at: u64, data: &[u8], cc: &mut u8) -> Vec<Cue> {
        let mut out = Vec::new();
        s.push(&packetize(s.pid, &audio_pes(at, data), cc), None, &mut out);
        out
    }

    /// Runs of every length there is a code for, over and past the borders between them.
    fn picture(width: usize, height: usize, colours: usize) -> Vec<u8> {
        let mut x = 7u32;
        let mut out = Vec::new();
        while out.len() < width * height {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let run = [1, 2, 3, 5, 9, 11, 26, 30, 140, 300][(x >> 16) as usize % 10];
            out.extend(std::iter::repeat_n(((x >> 8) as usize % colours) as u8, run));
        }
        out.truncate(width * height);
        out
    }

    #[test]
    fn a_picture_comes_as_it_was_sent_at_every_depth() {
        let grey = |n: usize| (0..n).map(|i| if i == 0 { [0; 4] } else { [(i * 255 / (n - 1)) as u8; 3].into_iter().chain([255]).collect::<Vec<_>>().try_into().unwrap() }).collect::<Vec<[u8; 4]>>();
        for (depth, n) in [(2, 4), (4, 16), (8, 256)] {
            let mut s = Subtitles::new(0x105, 3, 3);
            let (width, height) = (701, 39);
            let codes = picture(width, height, n);
            let set = display_set(3, 1, (1920, 1080), &[synth::Region { x: 200, y: 900, width, depth, codes: codes.clone() }], &grey(n));
            let got = receive(&mut s, 180_000, &set, &mut 0);
            assert_eq!(got.len(), 1);
            let (c, a) = (&got[0], &got[0].areas[0]);
            assert_eq!((c.at, c.for_us, c.screen), (Some(2_000_000), 10_000_000, (1920, 1080)));
            assert_eq!((a.x, a.y, a.width, a.height), (200, 900, width, height));
            for (i, (px, &code)) in a.rgba.chunks(4).zip(&codes).enumerate() {
                let want = grey(n)[code as usize];
                assert!(px.iter().zip(want).all(|(&a, b)| a.abs_diff(b) <= 3), "{depth} bits, pixel {i}: {px:?} for {want:?}");
            }
        }
    }

    #[test]
    fn an_empty_set_takes_the_last_one_off_and_other_languages_are_left_alone() {
        let mut s = Subtitles::new(0x105, 3, 3);
        let mut cc = 0;
        let line = synth::Region { x: 0, y: 0, width: 8, depth: 4, codes: vec![1; 16] };
        let set = |page| display_set(page, 1, (720, 576), &[line.clone()], &[[0; 4], [255; 4]]);
        assert!(receive(&mut s, 0, &set(4), &mut cc).is_empty());
        assert_eq!(receive(&mut s, 0, &set(3), &mut cc)[0].areas[0].rgba, vec![255; 64]);
        let off = receive(&mut s, 0, &display_set(3, 2, (720, 576), &[], &[]), &mut cc);
        assert_eq!((off.len(), off[0].areas.len()), (1, 0));
    }

    #[test]
    fn colours_nobody_set_are_the_standards() {
        let Colours([two, four, eight]) = Colours::default();
        assert_eq!([two[0], two[1], two[2]], [[0; 4], [255; 4], [0, 0, 0, 255]]);
        assert_eq!([four[1], four[6], four[9]], [[255, 0, 0, 255], [0, 255, 255, 255], [128, 0, 0, 255]]);
        // red at a quarter; a third and two thirds of red; the same at half; light; dark
        assert_eq!([eight[1], eight[0x11], eight[0x19], eight[0x91], eight[0x99]], [[255, 0, 0, 64], [255, 0, 0, 255], [255, 0, 0, 128], [255, 128, 128, 255], [128, 0, 0, 255]]);
    }

    #[test]
    fn few_colours_go_through_a_table_and_one_may_be_a_hole() {
        let mut r = Region { width: 8, height: 2, depth: 1, colours: 0, codes: vec![9; 16], objects: vec![] };
        // four pixels of two bits, 0 to 3, by the standard's table; then by one of its own, with 1 for a hole
        let codes = [0x10, 0b0001_0110, 0b1100_0000];
        r.draw(&codes, 0, 0, false);
        r.draw(&[&[0x20, 0x21, 0x34][..], &codes, &[0xF0]].concat(), 4, 1, true);
        assert_eq!(r.codes, [0, 7, 8, 15, 9, 9, 9, 9, 9, 9, 9, 9, 2, 9, 3, 4]);
    }

    #[test]
    fn noise_never_fails_and_other_data_gives_nothing() {
        let mut s = Subtitles::new(0x105, 3, 3);
        let mut x = 1u32;
        let mut rnd = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x };
        let good = display_set(3, 1, (720, 576), &[synth::Region { x: 9, y: 9, width: 90, depth: 4, codes: picture(90, 20, 16) }], &[[0; 4], [255; 4]]);
        let mut cc = 0;
        for _ in 0..3000 {
            let mut bad = good.clone();
            for _ in 0..3 {
                let i = 2 + rnd() as usize % (bad.len() - 2);
                bad[i] = rnd() as u8;
            }
            receive(&mut s, 0, &bad, &mut cc);
        }
        let mut t = Subtitles::new(0x105, 3, 3);
        let teletext = crate::teletext::synth::data(&crate::teletext::synth::lines(&crate::teletext::synth::Page { number: 100, ..Default::default() }));
        assert!(receive(&mut t, 0, &teletext, &mut cc).is_empty());
    }
}
