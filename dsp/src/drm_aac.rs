//! AAC as DRM sends it (ETSI ES 201 980 V4.2.1, clause 5.4; V3.2.1, 5.3 for stations with unequal protection), written
//! again as plain AAC.
//!
//! DRM took a form of AAC that stands errors better (ISO/IEC 14496-3, object type 20), and no browser decodes it. What it
//! says is the same as plain AAC with 960 samples a frame, the form that DAB+ sends, so only the order changes:
//!
//! - The code words of the spectrum are mixed (HCR): each of the most important ones begins at a known place, and the
//!   rest fill the gaps between them.
//! - A codebook number may say how large the largest value is (VCB11), so that a damaged one shows.
//! - The settings of all channels come first, under a CRC, then the noise shaping (TNS), then the spectrum.
//! - What SBR and parametric stereo need stands at the end of the frame, back to front. Plain AAC has it in an element of
//!   its own.
//!
//! A frame whose CRC fails, or whose spectrum doesn't come out even, is left out: played, it would be noise.

use crate::aac_codes::{ESCAPE, scale_factor, word};
use crate::dab_audio::{AudioStats, Codec, aac_config};
use crate::drm::{AudioInfo, Stream, bytes, crc8, push_bits, take};
use crate::drm_audio::{Fields, TEXT, text_message};

/// Samples of a frame at the core's rate.
const SAMPLES: usize = 960;

/// Where the bands of the spectrum begin at 24 kHz and at 12 kHz, in long blocks and in short ones; each ends the table.
const EDGES_24K: [&[usize]; 2] = [
    &[
        0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 52, 60, 68, 76, 84, 92, 100, 108, 116, 124, 136, 148, 160, 172, 188, 204,
        220, 240, 260, 284, 308, 336, 364, 396, 432, 468, 508, 552, 600, 652, 704, 768, 832, 896, 960,
    ],
    &[0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 64, 76, 92, 108, 120],
];
const EDGES_12K: [&[usize]; 2] = [
    &[
        0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 100, 112, 124, 136, 148, 160, 172, 184, 196, 212, 228, 244, 260, 280, 300,
        320, 344, 368, 396, 424, 456, 492, 532, 572, 616, 664, 716, 772, 832, 896, 960,
    ],
    &[0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 60, 72, 88, 108, 120],
];

fn edges(rate: u32) -> Option<[&'static [usize]; 2]> {
    match rate {
        12_000 => Some(EDGES_12K),
        24_000 => Some(EDGES_24K),
        _ => None,
    }
}

// ---------- a frame ----------

/// A code word of the spectrum.
#[derive(Clone, Copy, Default)]
struct Word {
    bits: u64,
    len: usize,
    largest: u32,
}

/// A channel's part of a frame. The scale factors and the noise shaping are only carried over, as bits.
struct Channel {
    gain: u64,
    /// The codebook of each band, group after group.
    books: Vec<u8>,
    factors: Vec<u8>,
    tns: Option<Vec<u8>>,
    words: Vec<Word>,
}

/// What a frame says, whatever the order it came in.
struct Frame {
    /// Kind of window (2 is eight short ones) and its shape.
    window: u64,
    shape: u64,
    bands: usize,
    grouping: u64,
    /// Which bands hold the sum and the difference of the channels: the kind of the mask, and its bits.
    middle_side: (u64, Vec<u8>),
    channels: Vec<Channel>,
    /// The bits of SBR, as MPEG-4 writes them.
    sbr: Option<Vec<u8>>,
}

/// Where a code word of the spectrum belongs.
struct Place {
    book: u8,
    /// Four lines of the spectrum, counted from its low end, and the window they are in.
    unit: usize,
    window: usize,
}

impl Frame {
    fn short(&self) -> bool {
        self.window == 2
    }

    /// How many windows each group has: they share scale factors.
    fn groups(&self) -> Vec<usize> {
        let mut groups = vec![1];
        if self.short() {
            for i in (0..7).rev() {
                match self.grouping >> i & 1 {
                    1 => *groups.last_mut().unwrap() += 1,
                    _ => groups.push(1),
                }
            }
        }
        groups
    }

    /// The code words of a channel in the order of plain AAC.
    fn places(&self, books: &[u8], edges: &[&[usize]; 2]) -> Vec<Place> {
        let edges = edges[self.short() as usize];
        let mut out = Vec::new();
        let mut before = 0;
        for (g, &windows) in self.groups().iter().enumerate() {
            for band in 0..self.bands {
                let book = books[g * self.bands + band];
                if matches!(book, 0 | 13..=15) {
                    continue;
                }
                for window in before..before + windows {
                    for unit in edges[band] / 4..edges[band + 1] / 4 {
                        for _ in 0..if book < 5 { 1 } else { 2 } {
                            out.push(Place { book, unit, window });
                        }
                    }
                }
            }
            before += windows;
        }
        out
    }

    fn read_window(from: &mut Fields) -> Option<Frame> {
        from.get(1)?;
        let (window, shape) = (from.get(2)?, from.get(1)?);
        let (bands, grouping) = if window == 2 { (from.get(4)?, from.get(7)?) } else { (from.get(6)?, 0) };
        Some(Frame { window, shape, bands: bands as usize, grouping, middle_side: (0, Vec::new()), channels: Vec::new(), sbr: None })
    }

    fn write_window(&self, out: &mut Vec<u8>) {
        push_bits(out, self.window << 1 | self.shape, 4);
        if self.short() {
            push_bits(out, (self.bands as u64) << 7 | self.grouping, 11);
        } else {
            push_bits(out, self.bands as u64, 6);
        }
    }

    fn read_middle_side(&mut self, from: &mut Fields) -> Option<()> {
        let kind = from.get(2)?;
        self.middle_side.0 = kind;
        let used = if kind == 1 { self.bands * self.groups().len() } else { 0 };
        from.copy(&mut self.middle_side.1, used)?;
        (kind < 3).then_some(())
    }

    fn write_middle_side(&self, out: &mut Vec<u8>) {
        push_bits(out, self.middle_side.0, 2);
        out.extend(&self.middle_side.1);
    }

    /// Codebooks of the bands. With `virtual_books` a band of the largest values has a section and a number of its own.
    fn read_books(&self, from: &mut Fields, virtual_books: bool) -> Option<Vec<u8>> {
        let length_bits = if self.short() { 3 } else { 5 };
        let mut out = Vec::new();
        for _ in self.groups() {
            let end = out.len() + self.bands;
            while out.len() < end {
                let book = from.get(if virtual_books { 5 } else { 4 })? as u8;
                // 12 is not used, 13 is noise that DRM leaves to SBR
                if matches!(book, 12 | 13) {
                    return None;
                }
                let mut n = 1;
                if !virtual_books || !(book == ESCAPE || book > 15) {
                    n = 0;
                    loop {
                        let more = from.get(length_bits)? as usize;
                        n += more;
                        if more < (1 << length_bits) - 1 {
                            break;
                        }
                    }
                }
                if out.len() + n > end {
                    return None;
                }
                out.resize(out.len() + n, book);
            }
        }
        Some(out)
    }

    fn write_books(&self, books: &[u8], virtual_books: bool, out: &mut Vec<u8>) {
        let length_bits = if self.short() { 3 } else { 5 };
        let most = (1usize << length_bits) - 1;
        for group in books.chunks(self.bands.max(1)) {
            let alone = |b: u8| virtual_books && (b == ESCAPE || b > 15);
            for run in group.chunk_by(|a, b| a == b && !alone(*a)) {
                push_bits(out, run[0] as u64, if virtual_books { 5 } else { 4 });
                if !alone(run[0]) {
                    for _ in 0..run.len() / most {
                        push_bits(out, most as u64, length_bits);
                    }
                    push_bits(out, (run.len() % most) as u64, length_bits);
                }
            }
        }
    }

    fn read_factors(books: &[u8], from: &mut Fields) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        for _ in books.iter().filter(|&&b| b != 0) {
            let n = scale_factor(from.from.get(from.at..)?)?;
            from.copy(&mut out, n)?;
        }
        Some(out)
    }

    fn read_tns(&self, from: &mut Fields) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let [windows, filters, length, order] = if self.short() { [8, 1, 4, 3] } else { [1, 2, 6, 5] };
        for _ in 0..windows {
            let n = from.copy(&mut out, filters)?;
            let fine = if n > 0 { from.copy(&mut out, 1)? as usize } else { 0 };
            for _ in 0..n {
                from.copy(&mut out, length)?;
                let n = from.copy(&mut out, order)? as usize;
                if n > 0 {
                    let packed = from.copy(&mut out, 2)? as usize & 1;
                    from.copy(&mut out, n * (3 + fine - packed))?;
                }
            }
        }
        Some(out)
    }
}

// ---------- the order of the code words in DRM ----------

/// How soon a codebook's words come: those of the largest values first.
fn rank(book: u8) -> u8 {
    match book {
        ESCAPE => 0,
        16.. => 32 - book,
        _ => 17 + (10 - book) / 2,
    }
}

/// The largest value that a codebook allows.
fn limit(book: u8) -> u32 {
    match book {
        ESCAPE => 8191,
        16.. => [15, 31, 47, 63, 95, 127, 159, 191, 223, 255, 319, 383, 511, 767, 1023, 2047][book as usize - 16],
        _ => 12,
    }
}

/// The longest word of a codebook, its signs and escapes included.
fn longest(book: u8) -> usize {
    match book {
        ESCAPE => 49,
        // the first says that both values are below 16, which leaves the long words out
        16 => 14,
        16.. => 2 * (2 * (limit(book).ilog2() as usize - 4) + 5) + 7,
        _ => [11, 9, 20, 16, 13, 11, 14, 12, 17, 14][book as usize - 1],
    }
}

/// Goes through the bits of a mixed spectrum: `step` takes the number of a word and the place of its next bit, and says
/// whether that was its last one. True when all words ended and no bit is left.
fn mixed(places: &[Place], total: usize, longest_word: usize, mut step: impl FnMut(usize, usize) -> bool) -> bool {
    let mut order: Vec<usize> = (0..places.len()).collect();
    order.sort_by_key(|&i| (rank(places[i].book), places[i].unit, places[i].window));
    // the space is cut into segments, one for each of the most important words, as many as fit; the last has the rest
    let mut segments: Vec<(usize, usize)> = Vec::new();
    for &i in &order {
        let from = segments.last().map_or(0, |s| s.1);
        let to = from + longest(places[i].book).min(longest_word);
        if to > total {
            break;
        }
        segments.push((from, to));
    }
    let Some(last) = segments.last_mut() else { return places.is_empty() && total == 0 };
    last.1 = total;
    // then sets of as many words fill what is free, from the ends of the segments and from their beginnings in turn; a
    // word goes on in the next segment
    let n = segments.len();
    let mut ended = vec![false; places.len()];
    for (set, words) in order.chunks(n).enumerate() {
        for trial in 0..n {
            for (i, &w) in words.iter().enumerate() {
                let (from, to) = &mut segments[(i + trial) % n];
                while !ended[w] && from < to {
                    let at = if set % 2 == 0 { *from } else { *to - 1 };
                    if set % 2 == 0 {
                        *from += 1;
                    } else {
                        *to -= 1;
                    }
                    ended[w] = step(w, at);
                }
            }
        }
    }
    ended.iter().all(|&e| e) && segments.iter().all(|s| s.0 == s.1)
}

fn read_mixed(places: &[Place], bits: &[u8], longest_word: usize) -> Option<Vec<Word>> {
    let mut words = vec![Word::default(); places.len()];
    let whole = mixed(places, bits.len(), longest_word, |i, at| {
        let w = &mut words[i];
        w.bits = w.bits << 1 | bits[at] as u64;
        w.len += 1;
        match word(places[i].book.min(ESCAPE), w.bits, w.len) {
            Some((_, largest)) => {
                w.largest = largest;
                true
            }
            None => false,
        }
    });
    let sound = whole && words.iter().zip(places).all(|(w, p)| w.largest <= limit(p.book) && w.len <= longest_word);
    sound.then_some(words)
}

// ---------- DRM's frame, and plain AAC's ----------

/// A frame of DRM, and how many of its bits the CRC guards.
fn read_drm(bits: &[u8], stereo: bool, sbr: bool, edges: &[&[usize]; 2]) -> Option<(Frame, usize)> {
    let mut from = Fields { from: bits, at: 0 };
    let mut frame = Frame::read_window(&mut from)?;
    if frame.bands >= edges[frame.short() as usize].len() {
        return None;
    }
    if stereo {
        frame.read_middle_side(&mut from)?;
    }
    let mut shaped = Vec::new();
    let mut lengths = Vec::new();
    for _ in 0..1 + stereo as usize {
        shaped.push(from.get(1)? == 1);
        // prediction over long stretches isn't used
        if from.get(1)? == 1 {
            return None;
        }
        let gain = from.get(8)?;
        let books = frame.read_books(&mut from, true)?;
        let factors = Frame::read_factors(&books, &mut from)?;
        lengths.push((from.get(14)? as usize, from.get(6)? as usize));
        frame.channels.push(Channel { gain, books, factors, tns: None, words: Vec::new() });
    }
    for (i, _) in shaped.iter().enumerate().filter(|(_, s)| **s) {
        frame.channels[i].tns = Some(frame.read_tns(&mut from)?);
    }
    let guarded = from.at;
    for (i, (length, longest_word)) in lengths.into_iter().enumerate() {
        let spectrum = bits.get(from.at..from.at + length)?;
        from.at += length;
        let places = frame.places(&frame.channels[i].books, edges);
        frame.channels[i].words = read_mixed(&places, spectrum, longest_word)?;
    }
    if sbr {
        frame.sbr = Some(bits[from.at..].iter().rev().copied().collect());
    }
    Some((frame, guarded))
}

/// The frame as plain AAC: one element for the sound, one for SBR.
fn write_plain(frame: &Frame) -> Vec<u8> {
    let mut out = Vec::new();
    let pair = frame.channels.len() == 2;
    push_bits(&mut out, (pair as u64) << 4, 7);
    if pair {
        push_bits(&mut out, 1, 1); // both channels have the same window
        frame.write_window(&mut out);
        if !frame.short() {
            push_bits(&mut out, 0, 1); // no prediction
        }
        frame.write_middle_side(&mut out);
    }
    for c in &frame.channels {
        push_bits(&mut out, c.gain, 8);
        if !pair {
            frame.write_window(&mut out);
            if !frame.short() {
                push_bits(&mut out, 0, 1);
            }
        }
        let books: Vec<u8> = c.books.iter().map(|&b| if b > 15 { ESCAPE } else { b }).collect();
        frame.write_books(&books, false, &mut out);
        out.extend(&c.factors);
        push_bits(&mut out, 0, 1); // no pulses
        push_bits(&mut out, c.tns.is_some() as u64, 1);
        out.extend(c.tns.iter().flatten());
        push_bits(&mut out, 0, 1); // no gain control
        for w in &c.words {
            push_bits(&mut out, w.bits, w.len);
        }
    }
    if let Some(sbr) = &frame.sbr {
        // an element that fills, of the kind for SBR without a CRC; what is left over at its end is skipped
        let n = (4 + sbr.len()).div_ceil(8);
        push_bits(&mut out, 6, 3);
        push_bits(&mut out, n.min(15) as u64, 4);
        if n >= 15 {
            push_bits(&mut out, n as u64 - 14, 8);
        }
        let end = out.len() + 8 * n;
        push_bits(&mut out, 0b1101, 4);
        out.extend(sbr);
        out.resize(end, 0);
    }
    push_bits(&mut out, 7, 3);
    bytes(&out.chunks(8).flat_map(|c| (0..8).map(|i| c.get(i).copied().unwrap_or(0))).collect::<Vec<u8>>())
}

// ---------- the audio super frame ----------

/// The frames of a multiplex frame: five of 80 ms, or ten of 40 ms.
pub(crate) struct Aac {
    pub codec: Codec,
    pub stats: AudioStats,
    frames: usize,
    stereo: bool,
    sbr: bool,
    edges: [&'static [usize]; 2],
    /// How many times the CRC of SBR held, and how many it didn't.
    sbr_crc: [u32; 2],
}

impl Aac {
    pub fn new(info: &AudioInfo) -> Option<Aac> {
        let rate = info.sample_rate()?;
        let stereo = info.stereo()? && info.audio_mode == 2;
        let parametric = info.stereo()? && !stereo && info.sbr;
        let codec = Codec {
            kind: "aac",
            codec: ["mp4a.40.2", "mp4a.40.5", "mp4a.40.29"][info.sbr as usize + parametric as usize],
            name: info.codec()?.to_string(),
            sample_rate: rate << info.sbr as u32,
            channels: 1 + (stereo || parametric) as u32,
            description: aac_config(rate, info.sbr, stereo, parametric),
            frame_samples: (SAMPLES as u32) << info.sbr as u32,
        };
        let frames = if rate == 12_000 { 5 } else { 10 };
        Some(Aac { codec, stats: AudioStats::default(), frames, stereo, sbr: info.sbr, edges: edges(rate)?, sbr_crc: [0; 2] })
    }

    /// The frames of 400 ms; an empty one is lost. `strong` bytes at the beginning had the higher protection, which the
    /// older edition of DRM used for the beginning of each frame.
    pub fn push(&mut self, sf: &[u8], strong: usize) -> Vec<Vec<u8>> {
        let frames = split(sf, strong, self.frames);
        (0..self.frames)
            .map(|i| {
                let frame = frames.as_ref().and_then(|f| self.frame(&f[i].0, f[i].1));
                match frame {
                    Some(_) => self.stats.ok += 1,
                    None => self.stats.lost += 1,
                }
                frame.unwrap_or_default()
            })
            .collect()
    }

    fn frame(&mut self, frame: &[u8], crc: u8) -> Option<Vec<u8>> {
        let bits: Vec<u8> = frame.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect();
        let (mut frame, guarded) = read_drm(&bits, self.stereo, self.sbr, &self.edges)?;
        if crc8(&bits[..guarded]) != crc {
            return None;
        }
        frame.sbr = frame.sbr.and_then(|s| self.checked_sbr(s));
        Some(write_plain(&frame))
    }

    /// The bits of SBR behind their CRC. Where they end can't be told without reading them, but what fills the frame after
    /// them is zeros, which leaves a few places. If a station fills with something else, the CRC says nothing.
    fn checked_sbr(&mut self, bits: Vec<u8>) -> Option<Vec<u8>> {
        let (crc, sbr) = bits.split_at_checked(8)?;
        let end = sbr.iter().rposition(|&b| b == 1)? + 1;
        let good = (end..=sbr.len()).any(|n| crc8(&sbr[..n]) as u64 == take(crc));
        self.sbr_crc[!good as usize] += 1;
        (good || self.sbr_crc[1] > self.sbr_crc[0]).then(|| sbr.to_vec())
    }
}

/// Bytes of the borders at the beginning of a super frame: 12 bits for each frame but the first.
fn border_bytes(frames: usize) -> usize {
    (12 * (frames - 1)).div_ceil(8)
}

/// The frames of a super frame with their CRCs.
fn split(sf: &[u8], strong: usize, frames: usize) -> Option<Vec<(Vec<u8>, u8)>> {
    let head = border_bytes(frames);
    let payload = sf.len().checked_sub(head + frames)?;
    let mut borders = vec![0];
    for i in 0..frames - 1 {
        let at = 12 * i / 8;
        let v = u16::from_be_bytes([sf[at], sf[at + 1]]) as usize;
        let mut border = if i % 2 == 0 { v >> 4 } else { v & 0xFFF };
        // one past 4095 is told without its highest bit
        if border < borders[i] {
            border += 4096;
        }
        borders.push(border);
    }
    borders.push(payload);
    if borders.windows(2).any(|w| w[0] > w[1]) {
        return None;
    }
    // the beginnings of the frames, each before its CRC, or the CRCs alone; then the rest of the frames
    let begin = if strong > 0 { (strong.checked_sub(head)? / frames).checked_sub(1)? } else { 0 };
    let mut rest = head + frames * (begin + 1);
    (0..frames)
        .map(|i| {
            let at = head + i * (begin + 1);
            let n = (borders[i + 1] - borders[i]).checked_sub(begin)?;
            let frame = [sf.get(at..at + begin)?, sf.get(rest..rest + n)?].concat();
            rest += n;
            Some((frame, sf[at + begin]))
        })
        .collect()
}

// ---------- the other way: a DRM station's sound out of plain AAC ----------

/// A plain frame of one channel or two, with an element for SBR or without. None for tools that DRM hasn't.
fn read_plain(frame: &[u8], edges: &[&[usize]; 2]) -> Option<Frame> {
    let bits: Vec<u8> = frame.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect();
    let mut from = Fields { from: &bits, at: 0 };
    let mut out: Option<Frame> = None;
    loop {
        match from.get(3)? {
            pair @ 0..=1 => {
                from.get(4)?;
                let mut common = None;
                let window = |from: &mut Fields| {
                    let f = Frame::read_window(from)?;
                    (f.short() || from.get(1)? == 0).then_some(f)
                };
                if pair == 1 {
                    if from.get(1)? == 0 {
                        return None;
                    }
                    let mut f = window(&mut from)?;
                    f.read_middle_side(&mut from)?;
                    common = Some(f);
                }
                let mut channels = Vec::new();
                for _ in 0..=pair {
                    let gain = from.get(8)?;
                    let f = match common.take() {
                        Some(f) => f,
                        None => window(&mut from)?,
                    };
                    let books = f.read_books(&mut from, false)?;
                    let factors = Frame::read_factors(&books, &mut from)?;
                    if from.get(1)? == 1 {
                        return None;
                    }
                    let tns = if from.get(1)? == 1 { Some(f.read_tns(&mut from)?) } else { None };
                    if from.get(1)? == 1 {
                        return None;
                    }
                    let mut words = Vec::new();
                    for p in f.places(&books, edges) {
                        let mut w = Word::default();
                        while word(p.book, w.bits, w.len).is_none() {
                            w.bits = w.bits << 1 | from.get(1)?;
                            w.len += 1;
                        }
                        w.largest = word(p.book, w.bits, w.len)?.1;
                        words.push(w);
                    }
                    channels.push(Channel { gain, books, factors, tns, words });
                    common = Some(f);
                }
                out = common.map(|f| Frame { channels, ..f });
            }
            6 => {
                let mut n = from.get(4)? as usize;
                if n == 15 {
                    n += from.get(8)? as usize - 1;
                }
                let end = from.at + 8 * n;
                let kind = if n > 0 { from.get(4)? } else { 0 };
                if matches!(kind, 0b1101 | 0b1110) {
                    // the second kind has a CRC of its own
                    from.get(if kind == 0b1110 { 10 } else { 0 })?;
                    out.as_mut()?.sbr = Some(bits.get(from.at..end)?.to_vec());
                }
                from.at = end;
            }
            7 => return out,
            _ => return None,
        }
    }
}

/// The frame as DRM sends it, with `spare` bytes too many, and its CRC.
fn write_drm(frame: &Frame, edges: &[&[usize]; 2], spare: usize) -> (Vec<u8>, u8) {
    let mut out = Vec::new();
    frame.write_window(&mut out);
    if frame.channels.len() == 2 {
        frame.write_middle_side(&mut out);
    }
    let mut spectrum = Vec::new();
    for c in &frame.channels {
        // each band of large values gets the codebook that says how large they are
        let mut places = frame.places(&c.books, edges);
        let mut books = c.books.clone();
        let bands = edges[frame.short() as usize];
        let group_of: Vec<usize> = frame.groups().iter().enumerate().flat_map(|(g, &n)| std::iter::repeat_n(g, n)).collect();
        let band = |p: &Place| group_of[p.window] * frame.bands + bands.iter().rposition(|&e| e / 4 <= p.unit).unwrap_or(0);
        for (b, book) in books.iter_mut().enumerate().filter(|(_, book)| **book == ESCAPE) {
            let largest = places.iter().zip(&c.words).filter(|(p, _)| band(p) == b).map(|(_, w)| w.largest).max();
            *book = (16..32).find(|&v| largest.unwrap_or(0) <= limit(v)).unwrap_or(ESCAPE);
        }
        for p in &mut places {
            p.book = books[band(p)];
        }
        let total = c.words.iter().map(|w| w.len).sum();
        let longest_word = c.words.iter().map(|w| w.len).max().unwrap_or(0);
        push_bits(&mut out, (c.tns.is_some() as u64) << 1, 2);
        push_bits(&mut out, c.gain, 8);
        frame.write_books(&books, true, &mut out);
        out.extend(&c.factors);
        push_bits(&mut out, total as u64, 14);
        push_bits(&mut out, longest_word as u64, 6);
        let from = spectrum.len();
        spectrum.resize(from + total, 0);
        let mut sent = vec![0; c.words.len()];
        mixed(&places, total, longest_word, |i, at| {
            sent[i] += 1;
            spectrum[from + at] = (c.words[i].bits >> (c.words[i].len - sent[i]) & 1) as u8;
            sent[i] == c.words[i].len
        });
    }
    for c in &frame.channels {
        out.extend(c.tns.iter().flatten());
    }
    let crc = crc8(&out);
    out.extend(spectrum);
    // SBR from the end of the frame on, its bits back to front; zeros between the two
    let mut back = Vec::new();
    if let Some(sbr) = &frame.sbr {
        push_bits(&mut back, crc8(sbr) as u64, 8);
        back.extend(sbr);
    }
    out.resize((out.len() + back.len()).next_multiple_of(8) + 8 * spare - back.len(), 0);
    out.extend(back.iter().rev());
    (bytes(&out), crc)
}

/// A super frame of `len` bytes out of as many plain frames as it holds; `strong` as in [`Aac::push`]. None when they
/// don't fit. What is over goes to the last frame.
pub fn super_frame(frames: &[&[u8]], rate: u32, len: usize, strong: usize) -> Option<Vec<u8>> {
    let edges = edges(rate)?;
    let frames = frames.iter().map(|f| read_plain(f, &edges)).collect::<Option<Vec<Frame>>>()?;
    let mut all: Vec<(Vec<u8>, u8)> = frames.iter().map(|f| write_drm(f, &edges, 0)).collect();
    let head = border_bytes(all.len());
    let begin = if strong > 0 { (strong.checked_sub(head)? / all.len()).checked_sub(1)? } else { 0 };
    let payload = len.checked_sub(head + all.len())?;
    let spare = payload.checked_sub(all.iter().map(|f| f.0.len()).sum())?;
    *all.last_mut()? = write_drm(frames.last()?, &edges, spare);
    let mut borders = Vec::new();
    let mut end = 0;
    for f in &all[..all.len() - 1] {
        end += f.0.len();
        push_bits(&mut borders, end as u64 & 0xFFF, 12);
    }
    borders.resize(8 * head, 0);
    let mut out = bytes(&borders);
    for (f, crc) in &all {
        out.extend(f.get(..begin)?);
        out.push(*crc);
    }
    for (f, _) in &all {
        out.extend(&f[begin..]);
    }
    Some(out)
}

/// How `stream` is coded.
pub(crate) const STREAM: AudioInfo =
    AudioInfo { stream: 0, coding: 0, sbr: false, audio_mode: 0, rate: 3, text: true, config: Vec::new() };

/// A station's stream out of plain AAC at 24 kHz with one channel, ten frames each 400 ms, and a text that goes with it.
/// `len` and `strong` are bytes of 400 ms, all and those with the higher protection.
pub fn stream(frames: &[&[u8]], len: usize, strong: usize, text: &str) -> Option<Stream> {
    let said = text_message(text);
    let frames = frames
        .chunks_exact(10)
        .zip(said.iter().cycle())
        .map(|(f, t)| Some([&super_frame(f, 24_000, len.checked_sub(TEXT)?, strong)?[..], t].concat()))
        .collect::<Option<Vec<Vec<u8>>>>()?;
    (!frames.is_empty()).then_some(Stream { info: STREAM, strong, frames })
}

/// Frames that each stand after their length (u16, big-endian), as in the demo's clip.
pub fn clip_frames(mut data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while let [a, b, rest @ ..] = data {
        let n = (u16::from_be_bytes([*a, *b]) as usize).min(rest.len());
        out.push(&rest[..n]);
        data = &rest[n..];
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::drm::Rng;

    /// The demo's clip: plain AAC of 24 kHz, one channel.
    pub(crate) fn clip() -> Vec<&'static [u8]> {
        clip_frames(include_bytes!("../tests/data/drm-aac.bin"))
    }

    /// Its frames as the receiver gives them.
    pub(crate) fn heard() -> Vec<Vec<u8>> {
        clip().iter().map(|f| write_plain(&read_plain(f, &EDGES_24K).unwrap())).collect()
    }

    fn mono(sbr: bool, audio_mode: u8) -> AudioInfo {
        AudioInfo { stream: 0, coding: 0, sbr, audio_mode, rate: 3, text: false, config: Vec::new() }
    }

    #[test]
    fn carries_a_station_s_sound() {
        // an encoder may tell the codebooks in more pieces, so its frames are compared as they are written here
        let plain = heard();
        assert!(plain.iter().zip(clip()).all(|(a, b)| a.len() <= b.len()));
        for strong in [0, 14 + 10 * 21] {
            let mut aac = Aac::new(&mono(false, 0)).unwrap();
            for ten in plain.chunks(10) {
                let frames: Vec<&[u8]> = ten.iter().map(|f| &f[..]).collect();
                let sf = super_frame(&frames, 24_000, 872, strong).unwrap();
                assert_eq!(sf.len(), 872);
                assert_eq!(aac.push(&sf, strong), ten);
            }
            assert_eq!((aac.stats.ok, aac.stats.lost), (200, 0));
        }
    }

    /// Whatever a frame may say: long and short windows, both channels, every codebook, noise shaping, SBR.
    fn random_frame(r: &mut Rng, stereo: bool, sbr: bool, edges: &[&[usize]; 2]) -> Frame {
        let mut pick = |n: usize| r.below(n);
        let window = pick(4) as u64;
        let bands = pick(edges[(window == 2) as usize].len().min(25));
        let grouping = if window == 2 { pick(128) as u64 } else { 0 };
        let mut frame =
            Frame { window, shape: pick(2) as u64, bands, grouping, middle_side: (0, Vec::new()), channels: Vec::new(), sbr: None };
        let all = bands * frame.groups().len();
        if stereo {
            frame.middle_side.0 = pick(3) as u64;
            let used = if frame.middle_side.0 == 1 { all } else { 0 };
            frame.middle_side.1 = (0..used).map(|_| pick(2) as u8).collect();
        }
        for i in 0..1 + stereo as usize {
            let mut books: Vec<u8> = (0..all).map(|_| [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 14, 15][pick(12 + 2 * i)]).collect();
            // the encoder's codebooks often stay the same over a stretch
            for i in 1..all {
                if pick(3) > 0 {
                    books[i] = books[i - 1];
                }
            }
            let mut code = |fits: &dyn Fn(u64, usize) -> Option<(usize, u32)>| loop {
                let (mut bits, mut len) = (0u64, 0);
                while len < 50 {
                    bits = bits << 1 | pick(2) as u64;
                    len += 1;
                    if let Some((n, largest)) = fits(bits, len) {
                        if n == len && largest < 8192 {
                            return Word { bits, len, largest };
                        }
                        break;
                    }
                }
            };
            let words = frame.places(&books, edges).iter().map(|p| code(&|bits, n| word(p.book, bits, n))).collect();
            let mut factors = Vec::new();
            for _ in books.iter().filter(|&&b| b != 0) {
                let w = code(&|v, n| {
                    let mut bits = Vec::new();
                    push_bits(&mut bits, v, n);
                    scale_factor(&bits).map(|n| (n, 0))
                });
                push_bits(&mut factors, w.bits, w.len);
            }
            // one filter over five bands with three coefficients of 4 bits, or of 3 where the last flag is set
            let mut tns = Vec::new();
            for _ in 0..if window == 2 { 8 } else { 1 } {
                push_bits(&mut tns, 0b11, if window == 2 { 2 } else { 3 });
                push_bits(&mut tns, 5, if window == 2 { 4 } else { 6 });
                push_bits(&mut tns, 3, if window == 2 { 3 } else { 5 });
                let packed = pick(2);
                push_bits(&mut tns, (pick(2) << 1 | packed) as u64, 2);
                push_bits(&mut tns, pick(512) as u64, 12 - 3 * packed);
            }
            let tns = (pick(2) == 1).then_some(tns);
            frame.channels.push(Channel { gain: pick(256) as u64, books, factors, tns, words });
        }
        frame.sbr = sbr.then(|| (0..20 + pick(200)).map(|_| pick(2) as u8).chain([1]).collect());
        frame
    }

    #[test]
    fn writes_every_kind_of_frame_as_plain_aac() {
        let mut r = Rng(0x7A5C_31F7);
        for i in 0..400 {
            let (stereo, sbr) = (i % 2 == 1, i % 4 > 1);
            let rate = if i % 3 == 0 { 12_000 } else { 24_000 };
            let edges = edges(rate).unwrap();
            let frame = random_frame(&mut r, stereo, sbr, &edges);
            let total = |c: &Channel| c.words.iter().map(|w| w.len).sum::<usize>();
            if frame.channels.iter().any(|c| total(c) >= 1 << 14) {
                continue;
            }
            let plain = write_plain(&frame);
            let (drm, crc) = write_drm(&frame, &edges, i % 5);
            let mut aac = Aac::new(&AudioInfo { rate: if rate == 12_000 { 1 } else { 3 }, ..mono(sbr, 2 * stereo as u8) }).unwrap();
            // what a plain AAC decoder would read is what was sent, but for the zeros after SBR
            let mut heard = read_plain(&aac.frame(&drm, crc).unwrap(), &edges).unwrap();
            if let (Some(a), Some(b)) = (&mut heard.sbr, &frame.sbr) {
                assert!(a[b.len()..].iter().all(|&v| v == 0), "frame {i}");
                a.truncate(b.len());
            }
            assert_eq!(write_plain(&heard), plain, "frame {i}");
        }
    }

    #[test]
    fn leaves_out_a_broken_frame() {
        let mut r = Rng(0x3C19_55D3);
        let clip = clip();
        let sf = super_frame(&clip[..10], 24_000, 872, 0).unwrap();
        let mut aac = Aac::new(&mono(false, 0)).unwrap();
        let good = aac.push(&sf, 0);
        let mut wrong = 0;
        for _ in 0..500 {
            let mut broken = sf.clone();
            let bit = r.below(8 * sf.len());
            broken[bit / 8] ^= 0x80 >> (bit % 8);
            let out = aac.push(&broken, 0);
            let differ = out.iter().zip(&good).filter(|(a, b)| !a.is_empty() && a != b).count();
            wrong += differ;
        }
        // a wrong sign, or a word of the same length instead of another, doesn't show: DRM guards the settings only
        assert!(wrong < 250, "{wrong}");
        // noise has no frames
        let noise: Vec<u8> = (0..872).map(|_| r.below(256) as u8).collect();
        assert!(aac.push(&noise, 0).iter().all(|f| f.is_empty()));
        assert_eq!(aac.push(&[0; 10], 0), vec![Vec::<u8>::new(); 10]);
    }

    #[test]
    fn plays_without_a_broken_sbr() {
        let sbr: Vec<u8> = [1, 0, 1, 1, 0, 1, 0, 0, 1, 1].repeat(6);
        let mut sent = Vec::new();
        push_bits(&mut sent, crc8(&sbr) as u64, 8);
        sent.extend(&sbr);
        sent.extend([0; 5]);
        let mut aac = Aac::new(&mono(true, 0)).unwrap();
        for _ in 0..3 {
            assert_eq!(aac.checked_sbr(sent.clone()), Some(sent[8..].to_vec()));
        }
        let mut broken = sent.clone();
        broken[20] ^= 1;
        assert_eq!(aac.checked_sbr(broken), None);
    }
}
