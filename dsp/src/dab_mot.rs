//! Pictures that DAB stations send along with their sound: covers, logos, the weather. The MOT slideshow (ETSI TS 101 499)
//! in the programme's own data (X-PAD): data groups of EN 300 401 with a CRC, their length announced before each, which
//! carry the segments of an object's header and body (EN 301 234).
//!
//! An object goes round for as long as it is on, so a segment lost comes again. A picture counts when all of its body is
//! there and begins as a JPEG or a PNG does, the two that a slideshow may use, whatever the header calls it.

use crate::dab::fib_crc;

/// The largest picture taken in: the enhanced profile's limit is 450 kB.
const MOST_BYTES: usize = 512 << 10;
/// Objects put together at a time: the one on now and the next one.
const OBJECTS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    pub mime: &'static str,
    pub name: Option<String>,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
struct Parts {
    got: Vec<Option<Vec<u8>>>,
    /// How many there are, once the last one came.
    of: Option<usize>,
}

impl Parts {
    fn put(&mut self, n: usize, last: bool, data: &[u8]) {
        if n * data.len() > MOST_BYTES {
            return;
        }
        if self.got.len() <= n {
            self.got.resize(n + 1, None);
        }
        self.got[n].get_or_insert_with(|| data.to_vec());
        if last {
            self.of = Some(n + 1);
        }
    }

    fn whole(&self) -> Option<Vec<u8>> {
        let parts = self.got.get(..self.of?)?;
        parts.iter().all(Option::is_some).then(|| parts.iter().flatten().flatten().copied().collect())
    }
}

#[derive(Default)]
struct Object {
    id: u16,
    header: Parts,
    body: Parts,
    done: bool,
}

/// Puts a station's pictures together from the sub-fields of its X-PAD.
#[derive(Default)]
pub struct Slideshow {
    /// The data group length indicator, and the length it announced.
    announced: Vec<u8>,
    len: Option<usize>,
    group: Option<Vec<u8>>,
    /// The latest last.
    objects: Vec<Object>,
    /// The last picture that came whole, until somebody takes it.
    pub slide: Option<Slide>,
}

impl Slideshow {
    /// A sub-field with the length of the next group (application type 1); `start`: with a contents indicator of its own.
    pub fn length(&mut self, data: &[u8], start: bool) {
        if start {
            self.announced.clear();
        }
        self.announced.extend_from_slice(data);
        if let Some(d) = self.announced.get(..4) {
            let good = fib_crc(&d[..2]) == u16::from_be_bytes([d[2], d[3]]);
            self.len = good.then(|| (u16::from_be_bytes([d[0], d[1]]) & 0x3FFF) as usize);
        }
    }

    /// A sub-field with a piece of a group (12: its start, 13: more of it).
    pub fn piece(&mut self, data: &[u8], start: bool) {
        if start {
            self.group = self.len.is_some().then(Vec::new);
        }
        let (Some(g), Some(len)) = (&mut self.group, self.len) else { return };
        g.extend_from_slice(data);
        if g.len() >= len {
            let g = self.group.take().expect("a group");
            self.len = None;
            self.take(&g[..len]);
        }
    }

    /// An MSC data group.
    fn take(&mut self, g: &[u8]) -> Option<()> {
        let (data, crc) = g.split_at_checked(g.len().checked_sub(2)?)?;
        // without a CRC nothing says that it is whole
        if data.len() < 2 || g[0] & 0x40 == 0 || fib_crc(data) != u16::from_be_bytes([crc[0], crc[1]]) {
            return None;
        }
        let kind = g[0] & 0x0F;
        let (segmented, access) = (g[0] & 0x20 != 0, g[0] & 0x10 != 0);
        let mut at = if g[0] & 0x80 != 0 { 4 } else { 2 };
        let word = |i: usize| Some(u16::from_be_bytes([*data.get(i)?, *data.get(i + 1)?]));
        if !(segmented && access) || !matches!(kind, 3 | 4) {
            return None;
        }
        let segment = word(at)?;
        let user = *data.get(at + 2)?;
        if user & 0x10 == 0 {
            return None;
        }
        let id = word(at + 3)?;
        at += 3 + (user & 0x0F) as usize;
        let size = (word(at)? & 0x1FFF) as usize;
        let piece = data.get(at + 2..at + 2 + size).filter(|p| !p.is_empty())?;
        let i = self.objects.iter().position(|o| o.id == id).unwrap_or_else(|| {
            if self.objects.len() == OBJECTS {
                self.objects.remove(0);
            }
            self.objects.push(Object { id, ..Default::default() });
            self.objects.len() - 1
        });
        let o = &mut self.objects[i];
        if o.done {
            return None;
        }
        let part = if kind == 3 { &mut o.header } else { &mut o.body };
        part.put((segment & 0x7FFF) as usize, segment & 0x8000 != 0, piece);
        let bytes = o.body.whole()?;
        // the header comes first; one that was missed is not waited for
        let name = o.header.whole().and_then(|h| content_name(&h));
        o.done = true;
        o.body = Parts::default();
        let mime = image(&bytes)?;
        self.slide = Some(Slide { mime, name, bytes });
        Some(())
    }
}

/// The kind of picture, by how it begins.
fn image(b: &[u8]) -> Option<&'static str> {
    match b {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Some("image/png"),
        _ => None,
    }
}

/// The object's name from the header's extension: parameter 12, its first byte the character set.
fn content_name(h: &[u8]) -> Option<String> {
    let mut at = 7;
    while at < h.len() {
        let (pli, id) = (h[at] >> 6, h[at] & 0x3F);
        at += 1;
        let len = match pli {
            0 => 0,
            1 => 1,
            2 => 4,
            _ => {
                let b = *h.get(at)? as usize;
                at += 1;
                if b & 0x80 == 0 {
                    b
                } else {
                    at += 1;
                    (b & 0x7F) << 8 | *h.get(at - 1)? as usize
                }
            }
        };
        let v = h.get(at..at + len)?;
        if id == 12 && len > 1 {
            return Some(crate::dab::label_text(v[0] >> 4, &v[1..])).filter(|s| !s.is_empty());
        }
        at += len;
    }
    None
}

// ---------- a synthetic slideshow, for tests and the demo ----------

pub mod synth {
    use super::*;

    fn with_crc(mut g: Vec<u8>) -> Vec<u8> {
        let crc = fib_crc(&g);
        g.extend(crc.to_be_bytes());
        g
    }

    /// The data groups of a picture: its header, then its body in segments of `size` bytes.
    pub fn groups(id: u16, name: &str, bytes: &[u8], size: usize) -> Vec<Vec<u8>> {
        let mut extension = vec![3 << 6 | 12, name.len() as u8 + 1, 15 << 4];
        extension.extend(name.as_bytes());
        let png = image(bytes) == Some("image/png");
        let core = (bytes.len() as u64) << 28 | (7 + extension.len() as u64) << 15 | 2 << 9 | if png { 3 } else { 1 };
        let header = [&core.to_be_bytes()[1..], &extension].concat();
        let group = |kind: u8, n: usize, last: bool, data: &[u8]| {
            let mut g = vec![0x70 | kind, (n as u8 & 15) << 4];
            g.extend(((last as u16) << 15 | n as u16).to_be_bytes());
            g.push(0x12);
            g.extend(id.to_be_bytes());
            g.extend((data.len() as u16).to_be_bytes());
            g.extend(data);
            with_crc(g)
        };
        let count = bytes.len().div_ceil(size);
        std::iter::once(group(3, 0, true, &header)).chain(bytes.chunks(size).enumerate().map(|(n, c)| group(4, n, n + 1 == count, c))).collect()
    }

    /// The groups going round, a few sub-fields of a variable X-PAD at a time.
    pub struct Carousel {
        groups: Vec<Vec<u8>>,
        group: usize,
        at: usize,
    }

    impl Carousel {
        pub fn new(groups: Vec<Vec<u8>>) -> Self {
            Self { groups, group: 0, at: 0 }
        }

        /// Up to `most` sub-fields, each with its contents indicator, that take at most `room` bytes with it.
        pub fn fields(&mut self, most: usize, mut room: usize) -> Vec<(u8, Vec<u8>)> {
            const LENS: [usize; 8] = [4, 6, 8, 12, 16, 24, 32, 48];
            let mut out = Vec::new();
            while let Some(g) = self.groups.get(self.group) {
                let start = self.at == 0;
                let before = if start { 5 } else { 0 };
                if out.len() + 1 + start as usize > most || room < before + 5 {
                    break;
                }
                let left = g.len() - self.at;
                let fits = (0..8).rev().find(|&k| LENS[k] + 1 + before <= room).expect("room");
                let code = (0..=fits).find(|&k| LENS[k] >= left).unwrap_or(fits);
                if start {
                    out.push((1, with_crc((g.len() as u16).to_be_bytes().to_vec())));
                }
                let mut data = g[self.at..(self.at + LENS[code]).min(g.len())].to_vec();
                data.resize(LENS[code], 0);
                room -= before + 1 + data.len();
                out.push(((code as u8) << 5 | if start { 12 } else { 13 }, data));
                self.at += LENS[code];
                if self.at >= g.len() {
                    self.at = 0;
                    self.group = (self.group + 1) % self.groups.len();
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{Carousel, groups};
    use super::*;

    fn picture(n: usize) -> Vec<u8> {
        [&[0xFF, 0xD8, 0xFF, 0xE0][..], &(0..n).map(|i| (i * 31 % 251) as u8).collect::<Vec<_>>()].concat()
    }

    /// Everything but the sub-fields that `lost` names, counted from the first.
    fn play(c: &mut Carousel, s: &mut Slideshow, rounds: usize, lost: &[usize]) {
        let mut n = 0;
        for i in 0..rounds {
            for (ci, data) in c.fields(3, 40 + i * 13 % 110) {
                n += 1;
                if lost.contains(&n) {
                    continue;
                }
                match ci & 0x1F {
                    1 => s.length(&data, true),
                    app => s.piece(&data, app == 12),
                }
            }
        }
    }

    #[test]
    fn a_picture_comes_whole_with_its_name() {
        let mut s = Slideshow::default();
        play(&mut Carousel::new(groups(700, "okładka.jpg", &picture(3000), 256)), &mut s, 60, &[]);
        assert_eq!(s.slide.take(), Some(Slide { mime: "image/jpeg", name: Some("okładka.jpg".into()), bytes: picture(3000) }));
        // the same one again is no news, another is
        play(&mut Carousel::new(groups(700, "okładka.jpg", &picture(3000), 256)), &mut s, 60, &[]);
        assert_eq!(s.slide, None);
        play(&mut Carousel::new(groups(701, "b", &picture(500), 256)), &mut s, 20, &[]);
        assert_eq!(s.slide.take().map(|x| x.bytes.len()), Some(504));
    }

    #[test]
    fn what_was_lost_comes_the_next_time_round() {
        let mut s = Slideshow::default();
        let mut c = Carousel::new(groups(5, "x", &picture(3000), 256));
        play(&mut c, &mut s, 40, &[2, 9, 14, 23]);
        assert_eq!(s.slide, None);
        play(&mut c, &mut s, 80, &[]);
        assert_eq!(s.slide.take().map(|x| x.bytes), Some(picture(3000)));
    }

    #[test]
    fn what_is_no_picture_is_left_out() {
        let mut s = Slideshow::default();
        play(&mut Carousel::new(groups(5, "x", b"<svg xmlns='http://www.w3.org/2000/svg'/>", 256)), &mut s, 20, &[]);
        assert_eq!(s.slide, None);
        // nor is a group shorter than it says, or none at all
        for g in [&[][..], &[0x40], &[0x73, 0, 0], &[0xF4; 9]] {
            assert!(s.take(g).is_none());
        }
    }
}
