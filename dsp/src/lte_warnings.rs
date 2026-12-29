//! Public warnings on LTE: ETWS for earthquakes and tsunamis (SIB10 at once, SIB11 with the text) and CMAS for all the
//! rest, EU-Alert and WEA among them (SIB12). A cell says in SIB1 when it has any, and how often they come; the messages
//! are the pages of GSM's Cell Broadcast (cbs.rs) in one string, which SIB11 and SIB12 send a segment at a time.
//! TS 36.331 (6.2.2, 6.3.1) for the messages and TS 23.041 (9.4.2.2.5) for the string.

use std::collections::{BTreeMap, BTreeSet};

use crate::cbs::{self, Page};
use crate::lte_cell::{self, Bits};

/// One warning's part in a system information message.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    /// Earthquake, tsunami, both, a test: the identifier says which.
    Wordless { id: u16, serial: u16 },
    Segment { id: u16, serial: u16, number: u8, last: bool, text: Vec<u8>, coding: Option<u8> },
}

/// The octets of a string and, before them, how many: 7 bits, or 14 behind the bits 10.
fn octets(r: &mut Bits) -> Option<Vec<u8>> {
    let n = if r.take(1)? == 0 {
        r.take(7)?
    } else if r.take(1)? == 0 {
        r.take(14)?
    } else {
        return None;
    };
    (0..n).map(|_| r.take(8).map(|v| v as u8)).collect()
}

/// SIB11 and SIB12 up to their extensions; what they have in common.
fn segment(r: &mut Bits, coded: bool) -> Option<Part> {
    let (id, serial) = (r.take(16)? as u16, r.take(16)? as u16);
    let last = r.take(1)? == 1;
    let number = r.take(6)? as u8;
    let text = octets(r)?;
    let coding = if coded { Some(r.take(8)? as u8) } else { None };
    Some(Part::Segment { id, serial, number, last, text, coding })
}

/// The warnings of a SystemInformation message (BCCH-DL-SCH, unaligned PER). They have messages of their own, so whatever
/// else stands in one ends the reading.
fn parts(bits: &[u8]) -> Vec<Part> {
    let mut out = Vec::new();
    let _ = read_parts(&mut Bits { b: bits, i: 0 }, &mut out);
    out
}

fn read_parts(r: &mut Bits, out: &mut Vec<Part>) -> Option<()> {
    // c1, systemInformation, its release 8, no extension of it that we need
    if r.take(3)? != 0 {
        return None;
    }
    r.take(1)?;
    for _ in 0..=r.take(5)? {
        if r.take(1)? == 0 {
            let which = r.take(4)?;
            // those two may be extended, and then end the reading as well
            let extended = r.take(1)? == 1;
            let optional = r.take(1)? == 1;
            match which {
                8 => {
                    out.push(Part::Wordless { id: r.take(16)? as u16, serial: r.take(16)? as u16 });
                    r.take(16)?; // the kind of warning, once more
                    if optional {
                        r.i += 400; // a signature nobody used
                    }
                }
                9 => out.push(segment(r, optional)?),
                _ => return None,
            }
            if extended {
                return None;
            }
        } else {
            // a later SIB, in octets of its own
            if r.take(1)? != 0 {
                return None;
            }
            let which = r.take(6)?;
            let own: Vec<u8> = octets(r)?.iter().flat_map(|b| (0..8).rev().map(move |k| b >> k & 1)).collect();
            if which == 0 {
                let mut r = Bits { b: &own, i: 0 };
                r.take(1)?; // extended: with where the warning is for, after what we read
                let coded = r.take(1)? == 1;
                r.take(1)?; // an extension, after it too
                out.push(segment(&mut r, coded)?);
            }
        }
    }
    Some(())
}

/// The pages of a whole message: how many, then each in 82 octets and the number of those it uses.
fn pages(id: u16, serial: u16, coding: u8, message: &[u8]) -> Vec<Page> {
    let Some((&of, rest)) = message.split_first() else { return Vec::new() };
    rest.chunks_exact(83).take(of as usize).enumerate().filter_map(|(k, p)| cbs::read(id, serial, coding, k as u8 + 1, of, &p[..p[82].min(82) as usize])).collect()
}

#[derive(Default)]
struct Message {
    coding: Option<u8>,
    last: Option<u8>,
    segments: BTreeMap<u8, Vec<u8>>,
}

/// What a cell has sent so far: a long message may take more than one capture.
#[derive(Default)]
pub struct Warnings {
    messages: BTreeMap<(u16, u16), Message>,
}

/// Messages kept half read at most: a cell sends a few at a time.
const KEPT: usize = 32;

impl Warnings {
    /// The pages of the message that `part` belongs to, if it is whole now.
    fn add(&mut self, part: Part) -> Vec<Page> {
        match part {
            Part::Wordless { id, serial } => vec![cbs::wordless(id, serial)],
            Part::Segment { id, serial, number, last, text, coding } => {
                if self.messages.len() >= KEPT && !self.messages.contains_key(&(id, serial)) {
                    self.messages.clear();
                }
                let m = self.messages.entry((id, serial)).or_default();
                m.coding = m.coding.or(coding);
                if last {
                    m.last = Some(number);
                }
                m.segments.insert(number, text);
                let (Some(coding), Some(last)) = (m.coding, m.last) else { return Vec::new() };
                let whole: Option<Vec<&[u8]>> = (0..=last).map(|k| m.segments.get(&k).map(Vec::as_slice)).collect();
                whole.map(|w| pages(id, serial, coding, &w.concat())).unwrap_or_default()
            }
        }
    }

    /// The warnings on the carrier `offset_hz` from the middle of a capture, which has to hold the whole carrier: its
    /// beginning tells the cell and when they come, the rest has them. Returns the pages of those heard in this capture
    /// and whole by now.
    pub fn read(&mut self, cs8: &[u8], fs: f64, offset_hz: f64) -> Vec<Page> {
        let start = cs8.len().min(2 * (START_S * fs) as usize);
        let Some(cell) = lte_cell::read(&lte_cell::centred(&cs8[..start]), fs, offset_hz, None, None) else { return Vec::new() };
        let messages = cell.sib1.iter().flat_map(|s| s.si.iter().enumerate()).filter(|(_, m)| m.warns());
        let heard = messages.flat_map(|(n, _)| lte_cell::si_messages(cs8, fs, offset_hz, &cell, n)).flat_map(|bits| parts(&bits));
        let mut done = BTreeSet::new();
        let mut out = Vec::new();
        for part in heard {
            let (Part::Wordless { id, serial } | Part::Segment { id, serial, .. }) = part;
            if !done.contains(&(id, serial)) {
                let pages = self.add(part);
                if !pages.is_empty() {
                    done.insert((id, serial));
                }
                out.extend(pages);
            }
        }
        out
    }
}

/// As much of a capture as recognition takes to read a cell's SIB1.
const START_S: f64 = 0.08;

/// Messages with a warning, as a cell sends them (tests and the demo).
pub mod synth {
    use super::*;
    use crate::turbo::bits_of;

    /// The string of pages for `text`, in seven-bit letters, 93 a page.
    pub fn message(text: &str) -> Vec<u8> {
        let letters: Vec<char> = text.chars().collect();
        let pages: Vec<String> = letters.chunks(93).map(|c| c.iter().collect()).collect();
        let mut out = vec![pages.len() as u8];
        for p in &pages {
            out.extend_from_slice(&cbs::synth(0, 0, 0, 0x11, p)[6..]);
            out.push(82);
        }
        out
    }

    fn header(b: &mut Vec<u8>) {
        b.extend([0, 0, 0, 0]);
        b.extend(bits_of(0, 5)); // one SIB
    }

    fn string(b: &mut Vec<u8>, v: &[u8]) {
        if v.len() < 128 {
            b.extend(bits_of(v.len() as u32, 8));
        } else {
            b.extend(bits_of(0b10 << 14 | v.len() as u32, 16));
        }
        v.iter().for_each(|&o| b.extend(bits_of(o as u32, 8)));
    }

    /// SIB12 with the `k`-th segment of `of` of a message. The coding comes with the first.
    pub fn sib12(id: u16, serial: u16, coding: u8, k: usize, of: usize, message: &[u8]) -> Vec<u8> {
        let part = message.chunks(message.len().div_ceil(of)).nth(k).expect("a segment");
        let mut s = vec![0, (k == 0) as u8, 0];
        s.extend(bits_of((id as u32) << 16 | serial as u32, 32));
        s.push((k + 1 == of) as u8);
        s.extend(bits_of(k as u32, 6));
        string(&mut s, part);
        if k == 0 {
            s.extend(bits_of(coding as u32, 8));
        }
        let own: Vec<u8> = s.chunks(8).map(|c| c.iter().enumerate().fold(0, |a, (i, &b)| a | b << (7 - i))).collect();
        let mut b = Vec::new();
        header(&mut b);
        b.extend([1, 0]);
        b.extend(bits_of(0, 6));
        string(&mut b, &own);
        b
    }

    /// SIB10: an earthquake, a tsunami or a test of them.
    pub fn sib10(id: u16, serial: u16) -> Vec<u8> {
        let mut b = Vec::new();
        header(&mut b);
        b.push(0);
        b.extend(bits_of(8, 4));
        b.extend([0, 0]);
        b.extend(bits_of((id as u32) << 16 | serial as u32, 32));
        b.extend(bits_of(0x0580, 16));
        b
    }
}

#[cfg(test)]
mod tests {
    use rustfft::num_complex::Complex32;

    use super::*;
    use crate::lte_cell::synth::{Cell, downlink, sib1_bits_warning};

    const TEXT: &str = "TEST. This is a made-up warning of the SDRetriever tests, long enough to take three pages of a \
        Cell Broadcast message and so three segments, which a cell sends one after another. There is no danger, and nothing to do about it.";

    fn cell(n_rb: usize, use_1c: bool, tdd: Option<u8>, sib: u8, warnings: Vec<Vec<u8>>) -> Cell {
        let (band, config) = (if tdd.is_some() { 38 } else { 20 }, tdd.map(|t| (t, 7)));
        Cell { pci: 301, n_rb, ports: 2, sfn0: 1019, sib1: sib1_bits_warning(&[("001", "01")], 4711, 0x12345 << 8 | 7, band, config, Some(sib)), use_1c, tdd, warnings }
    }

    /// The cell as a radio takes it at 20 MS/s: `offset_hz` off, in noise, with a clock `ppm` off.
    fn received(c: &Cell, ms: usize, offset_hz: f64, ppm: f64, noise: f32) -> Vec<u8> {
        let (x, fs) = downlink(c, ms, noise, 11);
        let mut x = crate::filter::resample_poly(&x, 20_000_000, fs as usize);
        crate::fm::Mixer::new(-offset_hz, 20e6).process(&mut x);
        let peak = x.iter().fold(0f32, |a, v| a.max(v.re.abs()).max(v.im.abs()));
        (0..x.len() - 4)
            .map_while(|i| {
                let at = i as f64 * (1.0 + ppm * 1e-6) + 1.0;
                let (k, t) = (at as usize, at.fract() as f32);
                let p: &[Complex32] = x.get(k - 1..k + 3)?;
                // Catmull–Rom
                Some(p[1] + (p[2] - p[0] + (p[0] * 2.0 - p[1] * 5.0 + p[2] * 4.0 - p[3] + (p[1] * 3.0 - p[0] - p[2] * 3.0 + p[3]) * t) * t) * (0.5 * t))
            })
            .flat_map(|v| [v.re, v.im].map(|v| (v / peak * 110.0).round() as i8 as u8))
            .collect()
    }

    fn text(pages: &[Page]) -> String {
        pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    fn segments(id: u16, of: usize) -> Vec<Vec<u8>> {
        (0..of).map(|k| synth::sib12(id, 0x5120, 0x01, k, of, &synth::message(TEXT))).collect()
    }

    #[test]
    fn segments_make_a_message_in_any_order() {
        let mut w = Warnings::default();
        let all: Vec<Part> = segments(0x1112, 3).iter().flat_map(|b| parts(b)).collect();
        assert_eq!(all.len(), 3);
        assert!(w.add(all[2].clone()).is_empty());
        assert!(w.add(all[0].clone()).is_empty());
        let p = w.add(all[1].clone());
        assert_eq!((p.len(), p[0].of, p[0].kind, p[0].language.as_deref()), (3, 3, "alert", Some("en")));
        // a page ends in the middle of a word here, so compare without the spaces
        assert_eq!(text(&p).replace(' ', ""), TEXT.replace(' ', ""));
        assert_eq!(parts(&synth::sib10(0x1103, 7)), [Part::Wordless { id: 0x1103, serial: 7 }]);
        assert_eq!(w.add(Part::Wordless { id: 0x1103, serial: 7 })[0].kind, "test");
    }

    #[test]
    fn broken_messages_are_no_warnings() {
        let whole = segments(0x1112, 3).remove(0);
        for n in [0, 5, 12, 60, whole.len() - 40] {
            assert!(parts(&whole[..n]).is_empty(), "{n}");
        }
        assert!(pages(1, 1, 1, &[]).is_empty());
        assert!(pages(1, 1, 1, &[15, 1, 2, 3]).is_empty());
    }

    #[test]
    fn a_warning_in_three_segments_off_a_drifting_receiver() {
        let c = cell(50, false, None, 12, segments(0x1112, 3));
        let heard = Warnings::default().read(&received(&c, 380, 1.3e6 + 700.0, 22.0, 0.15), 20e6, 1.3e6);
        assert_eq!(heard.len(), 3);
        assert_eq!(text(&heard).replace(' ', ""), TEXT.replace(' ', ""));
    }

    #[test]
    fn segments_come_together_over_captures() {
        let c = cell(25, true, None, 12, segments(0x111C, 3));
        let mut w = Warnings::default();
        let cs8 = received(&c, 420, -2e6, -15.0, 0.1);
        let (first, rest) = cs8.split_at((0.19 * 20e6) as usize * 2);
        assert!(w.read(first, 20e6, -2e6).is_empty());
        let heard = w.read(rest, 20e6, -2e6);
        assert_eq!((heard.len(), heard[0].kind), (3, "test"));
        // the next capture tells only what it heard itself
        assert!(w.read(&rest[..(0.085 * 20e6) as usize * 2], 20e6, -2e6).len() <= 3);
    }

    #[test]
    fn an_earthquake_on_a_tdd_cell() {
        let c = cell(50, false, Some(2), 10, vec![synth::sib10(0x1100, 0x3001)]);
        let heard = Warnings::default().read(&received(&c, 200, 0.4e6, 10.0, 0.1), 20e6, 0.4e6);
        assert_eq!(heard, [cbs::wordless(0x1100, 0x3001)]);
    }

    #[test]
    fn a_cell_without_warnings_has_none() {
        let mut c = cell(50, false, None, 12, Vec::new());
        assert!(Warnings::default().read(&received(&c, 200, 0.0, 0.0, 0.1), 20e6, 0.0).is_empty());
        c.sib1 = crate::lte_cell::synth::sib1_bits(&[("001", "01")], 1, 2, 20);
        assert!(Warnings::default().read(&received(&c, 200, 0.0, 0.0, 0.1), 20e6, 0.0).is_empty());
    }
}
