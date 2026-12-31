//! HDC, the sound of HD Radio, written again as the AAC that browsers decode.
//!
//! Its makers never published it, but the receiver nrsc5 (Theori) comes with a patch by which the free decoder faad2 reads
//! it, and that shows what it is: AAC-LC (ISO/IEC 14496-3) at 22.05 kHz with 1024 samples a frame, and SBR on top of it up
//! to 44.1 kHz. The codes, the bands and the sound are AAC's, so a frame can be rewritten bit by bit. What differs is the
//! order, and what is left out:
//!
//! - A packet is one frame, of one channel or of a pair, which its first three bits tell. There are no tags, no list of
//!   elements and no word for the end.
//! - The window comes first and is common to both channels: its shape before its kind, the other way round than in AAC, and
//!   without the bit for prediction. A pair has its mask of sums and differences there too.
//! - Then comes the noise shaping (TNS) of every channel. A long window always has one filter, so their number isn't sent.
//! - Then each channel's gain, codebooks, scale factors and spectrum, as in AAC. Pulses and gain control don't exist.
//! - SBR has the rest of the packet, behind the number that AAC gives to elements that fill, and a bit. It says neither its
//!   length nor its kind. That of a single channel has one bit more, before the grid of its envelopes.
//!
//! A single channel may be made into stereo by its SBR. HDC does that as the first edition of DRM did, in a part that
//! AAC's decoders pass over, so such a programme plays in mono.

use crate::aac_codes::{ESCAPE, scale_factor, word};
use crate::dab_audio::Codec;

/// Where the bands of the spectrum begin at 22.05 kHz, in a long window and in a short one; the end of the last closes it.
const LONG: [usize; 48] = [
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 52, 60, 68, 76, 84, 92, 100, 108, 116, 124, 136, 148, 160, 172, 188, 204, 220,
    240, 260, 284, 308, 336, 364, 396, 432, 468, 508, 552, 600, 652, 704, 768, 832, 896, 960, 1024,
];
const SHORT: [usize; 16] = [0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 64, 76, 92, 108, 128];

/// The codebooks that aren't of the spectrum: of a band without sound, one not given out, noise, and the two of bands that
/// a pair shares.
const SILENT: u8 = 0;
const RESERVED: u8 = 12;
const NOISE: u8 = 13;

/// The bits of the longest word of the spectrum fit into this many.
const LONGEST: usize = 56;

/// What a decoder has to know. SBR is always announced: without any the sound still comes at 44.1 kHz.
pub fn codec(stereo: bool) -> Codec {
    let channels = 1 + stereo as u32;
    Codec {
        kind: "aac",
        codec: "mp4a.40.5",
        name: "HDC".into(),
        sample_rate: 44_100,
        channels,
        // AAC-LC at 22.05 kHz, then SBR at 44.1 kHz
        description: vec![0x13, 0x80 | (channels as u8) << 3, 0x56, 0xE5, 0xA0],
        frame_samples: 2048,
    }
}

/// A packet as a frame of plain AAC, and whether it is stereo. None when it isn't whole.
pub fn to_aac(packet: &[u8]) -> Option<(Vec<u8>, bool)> {
    let f = read_hdc(&bits_of(packet))?;
    Some((write_aac(&f), f.channels.len() == 2))
}

fn bits_of(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect()
}

fn bytes_of(bits: &[u8]) -> Vec<u8> {
    bits.chunks(8).map(|c| c.iter().fold(0, |v, b| v << 1 | b) << (8 - c.len())).collect()
}

fn put(out: &mut Vec<u8>, v: u64, n: usize) {
    out.extend((0..n).rev().map(|i| (v >> i & 1) as u8));
}

struct Bits<'a> {
    from: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn get(&mut self, n: usize) -> Option<u64> {
        let v = self.from.get(self.at..self.at + n)?.iter().fold(0, |v, &b| v << 1 | b as u64);
        self.at += n;
        Some(v)
    }

    fn copy(&mut self, out: &mut Vec<u8>, n: usize) -> Option<u64> {
        let from = self.at;
        let v = self.get(n)?;
        out.extend(&self.from[from..self.at]);
        Some(v)
    }
}

/// A channel's part of a frame, as bits in the order of AAC.
#[derive(Clone, Debug, Default, PartialEq)]
struct Channel {
    gain: u64,
    /// The codebooks and the scale factors.
    scaling: Vec<u8>,
    /// Noise shaping, with the number of its filters.
    tns: Option<Vec<u8>>,
    spectrum: Vec<u8>,
}

/// What a frame says, whatever the order it came in.
#[derive(Clone, Debug, Default, PartialEq)]
struct Frame {
    /// The kind of the window (2 is eight short ones), and its shape.
    window: u64,
    shape: u64,
    bands: usize,
    grouping: u64,
    /// Which bands hold the sum and the difference of a pair.
    middle_side: Vec<u8>,
    channels: Vec<Channel>,
    /// SBR, as AAC has it.
    sbr: Option<Vec<u8>>,
}

impl Frame {
    fn short(&self) -> bool {
        self.window == 2
    }

    fn edges(&self) -> &'static [usize] {
        if self.short() { &SHORT } else { &LONG }
    }

    /// How many windows each group has: they share scale factors.
    fn groups(&self) -> Vec<usize> {
        let mut groups = vec![1];
        for i in (0..if self.short() { 7 } else { 0 }).rev() {
            match self.grouping >> i & 1 {
                1 => *groups.last_mut().unwrap() += 1,
                _ => groups.push(1),
            }
        }
        groups
    }

    /// The bands of a window whose kind and shape are known, and how its groups go.
    fn read_bands(&mut self, from: &mut Bits) -> Option<()> {
        if self.short() {
            (self.bands, self.grouping) = (from.get(4)? as usize, from.get(7)?);
        } else {
            self.bands = from.get(6)? as usize;
        }
        (self.bands < self.edges().len()).then_some(())
    }

    fn write_bands(&self, out: &mut Vec<u8>) {
        put(out, self.bands as u64, if self.short() { 4 } else { 6 });
        put(out, self.grouping, if self.short() { 7 } else { 0 });
    }

    fn read_middle_side(&mut self, from: &mut Bits) -> Option<()> {
        let kind = from.copy(&mut self.middle_side, 2)?;
        let used = if kind == 1 { self.bands * self.groups().len() } else { 0 };
        for _ in 0..used {
            from.copy(&mut self.middle_side, 1)?;
        }
        (kind < 3).then_some(())
    }

    /// The codebook of every band, group after group, and the scale factors behind them.
    fn read_scaling(&self, from: &mut Bits, out: &mut Vec<u8>) -> Option<Vec<u8>> {
        let length_bits = if self.short() { 3 } else { 5 };
        let mut books = Vec::new();
        for _ in self.groups() {
            let end = books.len() + self.bands;
            while books.len() < end {
                let book = from.copy(out, 4)? as u8;
                let mut n = 0;
                loop {
                    let more = from.copy(out, length_bits)? as usize;
                    n += more;
                    if more < (1 << length_bits) - 1 {
                        break;
                    }
                }
                if book == RESERVED || books.len() + n > end {
                    return None;
                }
                books.resize(books.len() + n, book);
            }
        }
        let mut noise = false;
        for &book in books.iter().filter(|&&b| b != SILENT) {
            // the first band of noise says how loud it is without a code
            let first = book == NOISE && !noise;
            noise |= first;
            let n = if first { 9 } else { scale_factor(&from.from[from.at..])? };
            from.copy(out, n)?;
        }
        Some(books)
    }

    fn read_spectrum(&self, from: &mut Bits, books: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let edges = self.edges();
        for (group, &windows) in self.groups().iter().enumerate() {
            for band in 0..self.bands {
                let book = books[group * self.bands + band];
                if book == SILENT || book > ESCAPE {
                    continue;
                }
                let lines = windows * (edges[band + 1] - edges[band]);
                for _ in 0..lines / if book < 5 { 4 } else { 2 } {
                    let left = &from.from[from.at..];
                    let left = &left[..left.len().min(LONGEST)];
                    let (n, largest) = word(book, left.iter().fold(0, |v, &b| v << 1 | b as u64), left.len())?;
                    if largest > 8191 {
                        return None;
                    }
                    from.copy(&mut out, n)?;
                }
            }
        }
        Some(out)
    }

    /// Noise shaping as AAC has it. HDC doesn't say (`counted`) how many filters a long window has.
    fn read_tns(&self, from: &mut Bits, counted: bool) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let [windows, filters, length, order, most] = if self.short() { [8, 1, 4, 3, 7] } else { [1, 2, 6, 5, 12] };
        for _ in 0..windows {
            let n = if counted || self.short() {
                from.copy(&mut out, filters)?
            } else {
                put(&mut out, 1, filters);
                1
            };
            let fine = if n > 0 { from.copy(&mut out, 1)? as usize } else { 0 };
            for _ in 0..n {
                from.copy(&mut out, length)?;
                let n = from.copy(&mut out, order)? as usize;
                if n > most {
                    return None;
                }
                if n > 0 {
                    let packed = from.copy(&mut out, 2)? as usize & 1;
                    (0..n).try_for_each(|_| from.copy(&mut out, 3 + fine - packed).map(|_| ()))?;
                }
            }
        }
        Some(out)
    }
}

/// The settings at the beginning of SBR, common to both forms: its header and what the standard keeps for later.
fn sbr_head(from: &mut Bits, pair: bool, out: &mut Vec<u8>) -> Option<()> {
    if from.copy(out, 1)? == 1 {
        from.copy(out, 14)?;
        let more = from.copy(out, 2)?;
        from.copy(out, if more & 2 != 0 { 5 } else { 0 })?;
        from.copy(out, if more & 1 != 0 { 6 } else { 0 })?;
    }
    if from.copy(out, 1)? == 1 {
        from.copy(out, if pair { 8 } else { 4 })?;
    }
    Some(())
}

/// The number of AAC's element that fills. In HDC, SBR follows it.
const FILL: u64 = 6;

fn read_hdc(bits: &[u8]) -> Option<Frame> {
    let mut from = Bits { from: bits, at: 0 };
    let pair = match from.get(3)? {
        0 | 1 | 5 | 6 => false,
        2 | 7 => true,
        _ => return None,
    };
    if from.get(1)? == 1 {
        return None;
    }
    let mut f = Frame { shape: from.get(1)?, window: from.get(2)?, ..Frame::default() };
    f.read_bands(&mut from)?;
    if pair {
        f.read_middle_side(&mut from)?;
    }
    for _ in 0..1 + pair as usize {
        let tns = if from.get(1)? == 1 { Some(f.read_tns(&mut from, false)?) } else { None };
        f.channels.push(Channel { tns, ..Channel::default() });
    }
    for i in 0..f.channels.len() {
        let gain = from.get(8)?;
        let mut scaling = Vec::new();
        let books = f.read_scaling(&mut from, &mut scaling)?;
        let spectrum = f.read_spectrum(&mut from, &books)?;
        f.channels[i] = Channel { gain, scaling, spectrum, tns: f.channels[i].tns.take() };
    }
    if from.get(3) == Some(FILL) && from.get(1) == Some(1) {
        let mut sbr = Vec::new();
        // without its bit more the rest is as AAC has it
        if sbr_head(&mut from, pair, &mut sbr).is_some() && (pair || from.get(1).is_some()) {
            sbr.extend(&bits[from.at..]);
            f.sbr = Some(sbr);
        }
    }
    Some(f)
}

/// The frame as plain AAC: one element for the sound, one for SBR.
fn write_aac(f: &Frame) -> Vec<u8> {
    let mut out = Vec::new();
    let pair = f.channels.len() == 2;
    let window = |out: &mut Vec<u8>| {
        put(out, f.window << 1 | f.shape, 4);
        f.write_bands(out);
        // no prediction
        put(out, 0, !f.short() as usize);
    };
    put(&mut out, (pair as u64) << 4, 7);
    if pair {
        put(&mut out, 1, 1); // both channels have the same window
        window(&mut out);
        out.extend(&f.middle_side);
    }
    for c in &f.channels {
        put(&mut out, c.gain, 8);
        if !pair {
            window(&mut out);
        }
        out.extend(&c.scaling);
        put(&mut out, 0, 1); // no pulses
        put(&mut out, c.tns.is_some() as u64, 1);
        out.extend(c.tns.iter().flatten());
        put(&mut out, 0, 1); // no gain control
        out.extend(&c.spectrum);
    }
    // the longest that the element can be: a packet of HDC is never near it
    if let Some(sbr) = f.sbr.as_ref().filter(|s| s.len() + 4 <= 8 * 269) {
        let n = (4 + sbr.len()).div_ceil(8);
        put(&mut out, FILL, 3);
        put(&mut out, n.min(15) as u64, 4);
        if n >= 15 {
            put(&mut out, n as u64 - 14, 8);
        }
        let end = out.len() + 8 * n;
        put(&mut out, 0b1101, 4); // SBR without a CRC
        out.extend(sbr);
        out.resize(end, 0);
    }
    put(&mut out, 7, 3);
    bytes_of(&out)
}

/// A frame of AAC without a sound, in place of a lost one: a decoder counts the time by what it is given.
pub fn silence(stereo: bool) -> Vec<u8> {
    let channels = vec![Channel::default(); 1 + stereo as usize];
    write_aac(&Frame { middle_side: vec![0; 2], channels, ..Frame::default() })
}

/// The other way, for the app's demo and the tests.
pub mod synth {
    use super::*;
    use crate::aac_codes::code;
    use rustfft::num_complex::Complex32;
    use rustfft::{Fft, FftPlanner};
    use std::f32::consts::{PI, TAU};
    use std::sync::Arc;

    /// Samples a packet, at 22.05 kHz.
    pub const SAMPLES: usize = 1024;
    pub const RATE: f64 = 22_050.0;

    pub(super) fn write_hdc(f: &Frame) -> Vec<u8> {
        let mut out = Vec::new();
        let pair = f.channels.len() == 2;
        put(&mut out, if pair { 2 } else { 0 }, 3);
        put(&mut out, f.shape << 2 | f.window, 4);
        f.write_bands(&mut out);
        out.extend(&f.middle_side);
        for c in &f.channels {
            put(&mut out, c.tns.is_some() as u64, 1);
            out.extend(c.tns.iter().flatten().skip(if f.short() { 0 } else { 2 }));
        }
        for c in &f.channels {
            put(&mut out, c.gain, 8);
            out.extend(&c.scaling);
            out.extend(&c.spectrum);
        }
        if let Some(sbr) = &f.sbr {
            put(&mut out, FILL << 1 | 1, 4);
            let (mut from, mut head) = (Bits { from: sbr, at: 0 }, Vec::new());
            sbr_head(&mut from, pair, &mut head);
            out.extend(head);
            put(&mut out, 0, !pair as usize);
            out.extend(&sbr[from.at..]);
        }
        bytes_of(&out)
    }

    /// An encoder of the simplest kind: long windows only, one step for the whole spectrum, one codebook, no SBR. It does
    /// for tones.
    pub struct Encoder {
        fft: Arc<dyn Fft<f32>>,
        /// The samples before, which every window has once more.
        past: Vec<Vec<f32>>,
    }

    impl Encoder {
        pub fn new(channels: usize) -> Self {
            Self { fft: FftPlanner::new().plan_fft_forward(2 * SAMPLES), past: vec![vec![0.0; SAMPLES]; channels] }
        }

        /// A packet of at most `most` bytes from `SAMPLES` samples of each channel, 1 the loudest there is.
        pub fn packet(&mut self, sound: &[Vec<f32>], most: usize) -> Vec<u8> {
            let spectra: Vec<Vec<f32>> = (0..self.past.len()).map(|i| self.spectrum(i, &sound[i])).collect();
            let loudest = spectra.iter().flatten().fold(1f32, |m, v| m.max(v.abs()));
            // so fine that the largest value is some 500, or as coarse as the size asks for
            let finest = (100.0 + 4.0 * loudest.log2() - 48.0).clamp(0.0, 255.0) as u64;
            let silent = || write_hdc(&frame(&vec![vec![0.0; SAMPLES]; spectra.len()], 0));
            let fits = (finest..=255).step_by(3).map(|gain| write_hdc(&frame(&spectra, gain))).find(|p| p.len() <= most);
            fits.unwrap_or_else(silent)
        }

        /// The MDCT of the samples before and of these, as AAC counts it: a sample of 1 is 32 768.
        fn spectrum(&mut self, channel: usize, x: &[f32]) -> Vec<f32> {
            const N: f32 = 2.0 * SAMPLES as f32;
            let mut z: Vec<Complex32> = self.past[channel]
                .iter()
                .chain(x)
                .enumerate()
                .map(|(n, v)| Complex32::from_polar(v * 65_536.0 * (PI / N * (n as f32 + 0.5)).sin(), -PI * n as f32 / N))
                .collect();
            self.fft.process(&mut z);
            self.past[channel] = x.to_vec();
            (0..SAMPLES).map(|k| (z[k] * Complex32::from_polar(1.0, -TAU / N * (SAMPLES as f32 + 1.0) / 2.0 * (k as f32 + 0.5))).re).collect()
        }
    }

    fn frame(spectra: &[Vec<f32>], gain: u64) -> Frame {
        let step = 2f32.powf((gain as f32 - 100.0) / 4.0);
        let level = |v: &f32| (((v.abs() / step).powf(0.75) + 0.4054) as i32).min(8191) * if *v < 0.0 { -1 } else { 1 };
        let quantised: Vec<Vec<i32>> = spectra.iter().map(|s| s.iter().map(level).collect()).collect();
        let sounds = |b: usize| quantised.iter().any(|q| q[LONG[b]..LONG[b + 1]].iter().any(|&v| v != 0));
        let bands = (0..47).rev().find(|&b| sounds(b)).map_or(0, |b| b + 1);
        let channels = quantised
            .iter()
            .map(|q| {
                let lines = |b: usize| &q[LONG[b]..LONG[b + 1]];
                let books: Vec<u8> = (0..bands).map(|b| if lines(b).iter().any(|&v| v != 0) { ESCAPE } else { SILENT }).collect();
                let (mut scaling, mut spectrum) = (Vec::new(), Vec::new());
                for run in books.chunk_by(|a, b| a == b) {
                    put(&mut scaling, run[0] as u64, 4);
                    (0..run.len() / 31).for_each(|_| put(&mut scaling, 31, 5));
                    put(&mut scaling, run.len() as u64 % 31, 5);
                }
                for b in (0..bands).filter(|&b| books[b] == ESCAPE) {
                    // the same step as the band before
                    let (v, n) = code(11, 60);
                    put(&mut scaling, v, n);
                    lines(b).chunks(2).for_each(|p| put_pair(&mut spectrum, p));
                }
                Channel { gain, scaling, spectrum, tns: None }
            })
            .collect::<Vec<_>>();
        let middle_side = vec![0; if channels.len() == 2 { 2 } else { 0 }];
        Frame { bands, middle_side, channels, ..Frame::default() }
    }

    fn put_pair(out: &mut Vec<u8>, pair: &[i32]) {
        let size = |v: i32| v.unsigned_abs().min(16) as u16;
        let (v, n) = code(ESCAPE as usize - 1, 17 * size(pair[0]) + size(pair[1]));
        put(out, v, n);
        pair.iter().filter(|v| **v != 0).for_each(|v| put(out, (*v < 0) as u64, 1));
        for v in pair.iter().map(|v| v.unsigned_abs()).filter(|&v| v > 15) {
            // as many ones as it has bits more than five, a zero, and the bits after its first
            let n = v.ilog2() as usize;
            put(out, (1 << (n - 3)) - 2, n - 3);
            put(out, v as u64, n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{Encoder, RATE, SAMPLES, write_hdc};
    use super::*;
    use std::f32::consts::TAU;

    /// Frames each after its length.
    fn clip(mut b: &[u8]) -> Vec<&[u8]> {
        let mut out = Vec::new();
        while let [high, low, rest @ ..] = b {
            let (frame, more) = rest.split_at(u16::from_be_bytes([*high, *low]) as usize);
            out.push(frame);
            b = more;
        }
        out
    }

    /// A plain frame of one channel, or of a pair with a common window, and its SBR.
    fn read_aac(frame: &[u8]) -> Option<Frame> {
        let bits = bits_of(frame);
        let mut from = Bits { from: &bits, at: 0 };
        let mut f = Frame::default();
        loop {
            match from.get(3)? {
                pair @ 0..=1 => {
                    from.get(4)?;
                    let window = |f: &mut Frame, from: &mut Bits| {
                        from.get(1)?;
                        (f.window, f.shape) = (from.get(2)?, from.get(1)?);
                        f.read_bands(from)?;
                        (f.short() || from.get(1)? == 0).then_some(())
                    };
                    if pair == 1 {
                        (from.get(1)? == 1).then_some(())?;
                        window(&mut f, &mut from)?;
                        f.read_middle_side(&mut from)?;
                    }
                    for _ in 0..=pair {
                        let gain = from.get(8)?;
                        if pair == 0 {
                            window(&mut f, &mut from)?;
                        }
                        let mut scaling = Vec::new();
                        let books = f.read_scaling(&mut from, &mut scaling)?;
                        (from.get(1)? == 0).then_some(())?;
                        let tns = if from.get(1)? == 1 { Some(f.read_tns(&mut from, true)?) } else { None };
                        (from.get(1)? == 0).then_some(())?;
                        let spectrum = f.read_spectrum(&mut from, &books)?;
                        f.channels.push(Channel { gain, scaling, tns, spectrum });
                    }
                }
                FILL => {
                    let mut n = from.get(4)? as usize;
                    if n == 15 {
                        n += from.get(8)? as usize - 1;
                    }
                    let end = from.at + 8 * n;
                    if n > 0 && from.get(4)? == 0b1101 {
                        f.sbr = Some(bits.get(from.at..end)?.to_vec());
                    }
                    from.at = end;
                }
                7 => return Some(f),
                _ => return None,
            }
        }
    }

    /// Whether two frames say the same: what fills the last byte doesn't count.
    fn same(a: &Frame, b: &Frame) -> bool {
        // SBR is filled up with zeros to whole bytes
        let filled = |s: &Vec<u8>| s[..s.iter().rposition(|&b| b == 1).map_or(0, |i| i + 1)].to_vec();
        let trimmed = |f: &Frame| Frame { sbr: f.sbr.as_ref().map(filled), ..f.clone() };
        trimmed(a) == trimmed(b)
    }

    #[test]
    fn frames_of_an_aac_encoder_come_through_unchanged() {
        for (data, stereo) in [(&include_bytes!("../tests/data/hdc-stereo.bin")[..], true), (include_bytes!("../tests/data/hdc-mono.bin"), false)] {
            let (mut short, mut shaped, mut mixed, mut high, mut n) = (0, 0, 0, 0, 0);
            for frame in clip(data) {
                let f = read_aac(frame).expect("a frame of AAC");
                // a long window has one filter in HDC, or none
                if !f.short() && f.channels.iter().flat_map(|c| &c.tns).any(|t| t[..2] != [0, 1]) {
                    continue;
                }
                n += 1;
                short += f.short() as usize;
                shaped += f.channels.iter().any(|c| c.tns.is_some()) as usize;
                mixed += f.middle_side.contains(&1) as usize;
                high += f.sbr.is_some() as usize;
                let (aac, pair) = to_aac(&write_hdc(&f)).expect("a packet of HDC");
                assert_eq!(pair, stereo);
                assert!(same(&read_aac(&aac).expect("plain AAC"), &f));
            }
            println!("{n} frames: {short} of short windows, {shaped} with noise shaping, {mixed} with sums and differences, {high} with SBR");
            assert!(n > 35 && short > 0 && high > n / 2 && (mixed > 0) == stereo);
        }
    }

    #[test]
    fn a_tone_is_where_it_should_be() {
        for channels in [1, 2] {
            let mut e = Encoder::new(channels);
            for i in 0..6 {
                let tone = |hz: f32| (0..SAMPLES).map(|n| 0.5 * (TAU * hz * (i * SAMPLES + n) as f32 / RATE as f32).sin()).collect::<Vec<f32>>();
                let p = e.packet(&[tone(1000.0), tone(3000.0)][..channels], 200);
                assert!((20..=200).contains(&p.len()), "{} bytes", p.len());
                let f = read_hdc(&bits_of(&p)).unwrap();
                assert_eq!(f.channels.len(), channels);
                // the bands end a little above the highest tone: 1 kHz is line 93, 3 kHz line 279
                let at = if channels == 2 { 279 } else { 93 };
                assert!(i == 0 || LONG[f.bands] > at && LONG[f.bands - 1] < at + 60, "{} bands", f.bands);
                let (aac, _) = to_aac(&p).unwrap();
                assert!(same(&read_aac(&aac).unwrap(), &f));
            }
        }
    }

    #[test]
    fn silence_is_a_frame_with_nothing_in_it() {
        for stereo in [false, true] {
            let f = read_aac(&silence(stereo)).unwrap();
            assert_eq!((f.channels.len(), f.bands), (1 + stereo as usize, 0));
        }
    }

    #[test]
    fn a_broken_packet_is_none() {
        let whole = write_hdc(&read_aac(clip(include_bytes!("../tests/data/hdc-stereo.bin"))[10]).unwrap());
        assert!(to_aac(&whole).is_some());
        assert!(to_aac(&whole[..60]).is_none() && to_aac(&[]).is_none());
        // a kind of block that isn't given out
        assert!(to_aac(&[whole[0] & 0x1f | 3 << 5, whole[1]]).is_none());
    }
}
