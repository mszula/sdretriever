//! Pictures that a DAB station sends along with its sound (SlideShow): covers, the presenter, the weather. Written from
//! ETSI TS 101 499 (SlideShow), EN 301 234 (MOT, how objects are cut into segments and described) and EN 300 401 clauses
//! 5.3.3 and 7.4.5 (MSC data groups and their way through the X-PAD). `PadDecoder` in `dab_audio.rs` puts the data
//! groups together. A picture comes as a header (what it is, its name, when to show it) and a body in segments, repeated
//! for those who tuned in late, so segments that one round lost come from the next.

use crate::dab::{fib_crc, label_text};

/// The most a body may take: more than the 450 kB that the standard allows.
const MAX_BODY: usize = 512 << 10;
/// Objects being put together (a header update may come in the middle of another object), and pictures kept for a header
/// update to show later.
const OBJECTS: usize = 4;
const HELD: usize = 8;

/// MSC data group types.
const HEADER: u8 = 3;
const BODY: u8 = 4;

/// ContentType of a picture, and of a header update (its subtype 0).
const IMAGE: u8 = 2;
const TRANSPORT: u8 = 5;

/// When to show a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trigger {
    Now,
    /// Seconds since 1970, UTC.
    At(f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    pub name: String,
    /// "image/jpeg" or "image/png", by how the data begins.
    pub mime: &'static str,
    pub image: Vec<u8>,
    pub trigger: Trigger,
}

/// Segments of a header or a body, by number.
#[derive(Default)]
struct Parts {
    segments: Vec<Option<Vec<u8>>>,
    last: Option<usize>,
}

impl Parts {
    /// Whether the segment was new.
    fn put(&mut self, n: usize, last: bool, data: &[u8]) -> bool {
        if last {
            self.last = Some(n);
        }
        if self.segments.len() <= n {
            self.segments.resize(n + 1, None);
        }
        let new = self.segments[n].is_none();
        if new {
            self.segments[n] = Some(data.to_vec());
        }
        new
    }

    fn whole(&self) -> Option<Vec<u8>> {
        let s = self.segments.get(..=self.last?)?;
        s.iter().all(|x| x.is_some()).then(|| s.iter().flatten().flatten().copied().collect())
    }

    fn bytes(&self) -> usize {
        self.segments.iter().flatten().map(|s| s.len()).sum()
    }
}

struct Object {
    app: u8,
    id: u16,
    header: Parts,
    body: Parts,
    done: bool,
}

#[derive(Debug, PartialEq)]
struct Header {
    body_size: usize,
    content: u8,
    subtype: u16,
    name: Option<String>,
    trigger: Option<Trigger>,
}

/// The header core and the parameters that matter here.
fn header(h: &[u8]) -> Option<Header> {
    if h.len() < 7 {
        return None;
    }
    let core = h[..7].iter().fold(0u64, |v, &b| v << 8 | b as u64);
    let size = (core >> 15 & 0x1FFF) as usize;
    let mut out = Header { body_size: (core >> 28) as usize, content: (core >> 9 & 0x3F) as u8, subtype: (core & 0x1FF) as u16, name: None, trigger: None };
    if size < 7 || size > h.len() {
        return None;
    }
    let mut at = 7;
    while at < size {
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
        if at + len > size {
            return None;
        }
        let d = &h[at..at + len];
        at += len;
        match id {
            0x05 => out.trigger = trigger(d),
            0x0C if len > 1 => out.name = Some(label_text(d[0] >> 4, &d[1..])),
            _ => {}
        }
    }
    Some(out)
}

fn trigger(d: &[u8]) -> Option<Trigger> {
    if d.len() < 4 {
        return None;
    }
    let w = u32::from_be_bytes([d[0], d[1], d[2], d[3]]);
    if w >> 31 == 0 {
        return Some(Trigger::Now);
    }
    let day = (w >> 14 & 0x1FFFF) as f64 - 40_587.0;
    let seconds = if w >> 11 & 1 == 1 && d.len() >= 6 { (d[4] >> 2) as f64 } else { 0.0 };
    Some(Trigger::At(86_400.0 * day + 3600.0 * (w >> 6 & 0x1F) as f64 + 60.0 * (w & 0x3F) as f64 + seconds))
}

/// What the image says it is itself; nothing else is handed on.
fn mime(image: &[u8]) -> Option<&'static str> {
    if image.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if image.starts_with(b"\x89PNG\r\n\x1A\n") {
        Some("image/png")
    } else {
        None
    }
}

/// Puts a station's pictures together from its MSC data groups.
#[derive(Default)]
pub struct SlideShow {
    objects: Vec<Object>,
    /// Whose body came last: its segments are sent in one go.
    current: Option<(u8, u16)>,
    /// Whole pictures, those waiting for a header update among them.
    held: Vec<Slide>,
    out: Vec<Slide>,
    shown: Option<Slide>,
}

impl SlideShow {
    /// The pictures to show since the last call, each with its time.
    pub fn take(&mut self) -> Vec<Slide> {
        std::mem::take(&mut self.out)
    }

    /// One MSC data group as it came under X-PAD application type `app`. Other applications use them too: what is not a
    /// picture falls out by its header.
    pub fn push(&mut self, app: u8, g: &[u8]) {
        let Some((kind, id, n, last, data)) = segment(g) else { return };
        if kind != HEADER && kind != BODY {
            return;
        }
        let at = match self.objects.iter().position(|o| (o.app, o.id) == (app, id)) {
            Some(i) => {
                // the one heard last goes to the end
                let o = self.objects.remove(i);
                self.objects.push(o);
                self.objects.len() - 1
            }
            None => {
                if self.objects.len() == OBJECTS {
                    self.objects.remove(0);
                }
                self.objects.push(Object { app, id, header: Parts::default(), body: Parts::default(), done: false });
                self.objects.len() - 1
            }
        };
        let o = &mut self.objects[at];
        if kind == BODY && self.current != Some((app, id)) {
            self.current = Some((app, id));
            // another round of a picture that others came after: it goes on again
            if o.done {
                o.body = Parts::default();
                o.done = false;
            }
        }
        if o.done {
            return;
        }
        let parts = if kind == HEADER { &mut o.header } else { &mut o.body };
        if !parts.put(n, last, data) {
            return;
        }
        if o.header.bytes() + o.body.bytes() > MAX_BODY {
            self.objects.remove(at);
            return;
        }
        let Some(h) = o.header.whole().and_then(|h| header(&h)) else { return };
        if (h.content, h.subtype) == (TRANSPORT, 0) {
            self.objects.remove(at);
            self.update(h);
            return;
        }
        let Some(image) = o.body.whole() else { return };
        o.done = true;
        let Some(mime) = mime(&image).filter(|_| h.content == IMAGE && h.body_size == image.len()) else {
            // pieces of two versions, or no picture: from the start again
            o.body = Parts::default();
            o.done = h.content != IMAGE;
            return;
        };
        let slide = Slide { name: h.name.unwrap_or_default(), mime, image, trigger: h.trigger.unwrap_or(Trigger::Now) };
        self.held.retain(|s| s.name != slide.name);
        if self.held.len() == HELD {
            self.held.remove(0);
        }
        self.held.push(slide.clone());
        // without a time it waits for a header update, but some stations never send one: better the first than nothing
        if h.trigger.is_some() || self.shown.is_none() {
            self.show(slide);
        }
    }

    /// A header update says when to show a picture that came before.
    fn update(&mut self, h: Header) {
        let (Some(name), Some(trigger)) = (h.name, h.trigger) else { return };
        if let Some(s) = self.held.iter().find(|s| s.name == name) {
            let slide = Slide { trigger, ..s.clone() };
            self.show(slide);
        }
    }

    fn show(&mut self, slide: Slide) {
        if self.shown.as_ref() != Some(&slide) {
            self.shown = Some(slide.clone());
            self.out.push(slide);
        }
    }
}

/// An MSC data group that carries a segment of an object: (type, transport id, segment number, last, data).
fn segment(g: &[u8]) -> Option<(u8, u16, usize, bool, &[u8])> {
    let flags = *g.first()?;
    let end = if flags & 0x40 != 0 {
        let end = g.len().checked_sub(2)?;
        if fib_crc(&g[..end]) != u16::from_be_bytes([g[end], g[end + 1]]) {
            return None;
        }
        end
    } else {
        g.len()
    };
    // both the segment number and the transport id have to be there
    if flags & 0x30 != 0x30 {
        return None;
    }
    let at = if flags & 0x80 != 0 { 4 } else { 2 };
    let s = g.get(at..end)?;
    if s.len() < 5 || s[2] & 0x10 == 0 {
        return None;
    }
    let number = u16::from_be_bytes([s[0], s[1]]);
    let data = s.get(3 + (s[2] & 0x0F) as usize..)?;
    let size = (u16::from_be_bytes([*data.first()?, *data.get(1)?]) & 0x1FFF) as usize;
    let data = &data[2..];
    Some((flags & 0x0F, u16::from_be_bytes([s[3], s[4]]), (number & 0x7FFF) as usize, number >> 15 == 1, data.get(..size).unwrap_or(data)))
}

// ---------- pictures out (the demo and the tests) ----------

/// An MSC data group with one segment.
fn group(kind: u8, id: u16, n: usize, last: bool, data: &[u8]) -> Vec<u8> {
    let mut g = vec![0x70 | kind, 0];
    g.extend((n as u16 | (last as u16) << 15).to_be_bytes());
    g.push(0x12);
    g.extend(id.to_be_bytes());
    g.extend((data.len() as u16).to_be_bytes());
    g.extend_from_slice(data);
    let crc = fib_crc(&g);
    g.extend(crc.to_be_bytes());
    g
}

/// `trigger`: TriggerTime as it is sent, if at all.
fn header_group(id: u16, name: &str, body_size: usize, content: u8, subtype: u16, trigger: Option<&[u8]>) -> Vec<u8> {
    let mut ext = vec![0xC0 | 0x0C, name.len() as u8 + 1, 0xF0];
    ext.extend(name.bytes());
    if let Some(t) = trigger {
        ext.extend(if t.len() == 4 { vec![0x80 | 0x05] } else { vec![0xC0 | 0x05, t.len() as u8] });
        ext.extend_from_slice(t);
    }
    let core = (body_size as u64) << 28 | ((7 + ext.len()) as u64) << 15 | (content as u64) << 9 | subtype as u64;
    group(HEADER, id, 0, true, &[&core.to_be_bytes()[1..], &ext].concat())
}

/// A picture to be shown at once, as MSC data groups.
pub fn picture(id: u16, name: &str, image: &[u8]) -> Vec<Vec<u8>> {
    let subtype = if mime(image) == Some("image/png") { 3 } else { 1 };
    let mut out = vec![header_group(id, name, image.len(), IMAGE, subtype, Some(&[0; 4]))];
    let n = image.chunks(SEGMENT).count();
    out.extend(image.chunks(SEGMENT).enumerate().map(|(i, c)| group(BODY, id, i, i + 1 == n, c)));
    out
}

const SEGMENT: usize = 512;

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(n: usize, seed: u8) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8, 0xFF, 0xE0];
        v.extend((4..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)));
        v
    }

    fn all(show: &mut SlideShow, groups: &[Vec<u8>]) -> Vec<Slide> {
        groups.iter().for_each(|g| show.push(12, g));
        show.take()
    }

    #[test]
    fn a_picture_lost_in_places_is_completed_by_the_next_round() {
        let image = jpeg(3000, 1);
        let mut groups = picture(7, "cover.jpg", &image);
        let mut show = SlideShow::default();
        // a segment and a bit lost
        let whole = groups.clone();
        groups[2][20] ^= 4;
        groups.remove(4);
        assert!(all(&mut show, &groups).is_empty());
        let got = all(&mut show, &whole);
        assert_eq!(got, [Slide { name: "cover.jpg".into(), mime: "image/jpeg", image, trigger: Trigger::Now }]);
        // and the rounds after that say nothing new
        assert!(all(&mut show, &whole).is_empty());
    }

    #[test]
    fn pictures_take_turns() {
        let (a, b) = (picture(1, "a", &jpeg(1500, 1)), picture(2, "b", &jpeg(900, 2)));
        let mut show = SlideShow::default();
        let names: Vec<String> = [&a, &a, &b, &a, &b].iter().flat_map(|g| all(&mut show, g)).map(|s| s.name).collect();
        assert_eq!(names, ["a", "b", "a", "b"]);
    }

    #[test]
    fn a_header_update_shows_a_picture_sent_ahead() {
        let mut show = SlideShow::default();
        all(&mut show, &picture(1, "first", &jpeg(600, 1)));
        let image = jpeg(1300, 2);
        let mut ahead = picture(2, "next", &image);
        ahead[0] = header_group(2, "next", image.len(), IMAGE, 1, None);
        // 2026-12-30 (MJD 61404), 18:45:30 UTC
        let t = 1u64 << 47 | 61_404 << 30 | 1 << 27 | 18 << 22 | 45 << 16 | 30 << 10;
        let update = header_group(9, "next", 0, TRANSPORT, 0, Some(&t.to_be_bytes()[2..]));
        // in the middle of its body the update finds nothing to show, and the picture still comes together
        ahead.insert(2, update.clone());
        assert!(all(&mut show, &ahead).is_empty());
        let got = all(&mut show, &[update]);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].name.as_str(), got[0].trigger, &got[0].image), ("next", Trigger::At(1_798_656_330.0), &image));
    }

    #[test]
    fn what_is_no_picture_stays_out() {
        let mut show = SlideShow::default();
        // a script that says it is a picture, a wrong size, another kind of object, noise
        assert!(all(&mut show, &picture(1, "x.jpg", b"<svg onload=alert(1)>")).is_empty());
        let mut g = picture(2, "y", &jpeg(700, 1));
        g[0] = header_group(2, "y", 699, IMAGE, 1, Some(&[0; 4]));
        assert!(all(&mut show, &g).is_empty());
        let mut g = picture(3, "z", &jpeg(700, 1));
        g[0] = header_group(3, "z", 700, 1, 1, Some(&[0; 4]));
        assert!(all(&mut show, &g).is_empty());
        for n in 0..300usize {
            let noise: Vec<u8> = (0..n).map(|i| (i * i * 7 + n * 13) as u8 | 0x30).collect();
            show.push(12, &noise);
            let mut g = group(HEADER, 5, 0, true, &noise);
            show.push(12, &g);
            g.truncate(n / 2);
            show.push(12, &g);
        }
        assert!(show.take().is_empty());
    }

    #[test]
    fn a_body_without_an_end_is_dropped() {
        let mut show = SlideShow::default();
        for n in 0..3000 {
            show.push(12, &group(BODY, 1, n, false, &[1; 500]));
        }
        assert!(show.objects.iter().map(|o| o.body.bytes()).sum::<usize>() <= MAX_BODY);
    }
}
