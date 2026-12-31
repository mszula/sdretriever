//! The sound of a DRM service (ETSI ES 201 980 V4.2.1, clauses 5 and 6.5): the audio frames out of the bytes that the
//! multiplex has for it every 400 ms, in the form a browser decodes (WebCodecs), and the text message sent with them.
//!
//! - xHE-AAC (MPEG's USAC): each frame ends with a CRC-16, and its length runs over the borders of the 400 ms. What the
//!   decoder has to know beforehand comes in the SDC and is written again here as MPEG's own configuration.
//! - AAC: frames of a kind that no browser decodes, turned into those of plain AAC (drm_aac.rs).

use crate::dab::fib_crc;
use crate::dab_audio::{AudioStats, Codec};
use crate::drm::{AudioInfo, bytes, crc8, push_bits, take};
use crate::drm_aac::Aac;

/// The audio frames of one service.
pub(crate) enum Sound {
    Aac(Aac),
    Usac(Usac),
}

impl Sound {
    /// None for a coding that is reserved, or one whose configuration makes no sense.
    pub fn new(info: &AudioInfo) -> Option<Sound> {
        match info.coding {
            0 => Aac::new(info).map(Sound::Aac),
            3 => Usac::new(info).map(Sound::Usac),
            _ => None,
        }
    }

    pub fn codec(&self) -> &Codec {
        match self {
            Sound::Aac(a) => &a.codec,
            Sound::Usac(u) => &u.codec,
        }
    }

    pub fn stats(&self) -> AudioStats {
        match self {
            Sound::Aac(a) => a.stats,
            Sound::Usac(u) => u.stats,
        }
    }

    /// The audio super frame of 400 ms (its first `strong` bytes had the higher protection). Out come the frames that
    /// are whole with it; an empty one was lost, and stands for its silence.
    pub fn push(&mut self, bytes: &[u8], strong: usize) -> Vec<Vec<u8>> {
        match self {
            Sound::Aac(a) => a.push(bytes, strong),
            Sound::Usac(u) => u.push(bytes),
        }
    }
}

// ---------- xHE-AAC ----------

/// Super frames of xHE-AAC.
pub(crate) struct Usac {
    codec: Codec,
    stats: AudioStats,
    /// Bytes of the frame that began in an earlier super frame, and whether all of them are there. Before the first border
    /// it isn't known where a frame begins.
    open: Option<Vec<u8>>,
    /// The last two bytes of the payload before, for a border that is told only in the next super frame.
    last: [u8; 2],
    /// A frame that needs those before it can't be decoded after one was lost.
    ready: bool,
    /// Seconds of sound that the super frames so far should have given and haven't yet, and how many it was before the
    /// last one that was lost.
    owed_s: f64,
    usual_s: f64,
}

impl Usac {
    fn new(info: &AudioInfo) -> Option<Usac> {
        let rate = info.sample_rate()?;
        let (description, frame_samples) = usac_config(info)?;
        let codec = Codec {
            kind: "usac",
            codec: "mp4a.40.42",
            name: "xHE-AAC".to_string(),
            sample_rate: rate,
            channels: if info.stereo()? { 2 } else { 1 },
            description,
            frame_samples,
        };
        Some(Usac { codec, stats: AudioStats::default(), open: None, last: [0; 2], ready: false, owed_s: 0.0, usual_s: 0.0 })
    }

    fn frame_s(&self) -> f64 {
        self.codec.frame_samples as f64 / self.codec.sample_rate as f64
    }

    /// A frame that ended: kept if its CRC holds and what it builds on is there.
    fn close(&mut self, frame: Option<Vec<u8>>, out: &mut Vec<Vec<u8>>) {
        let good = frame.filter(|f| f.len() > 2 && fib_crc(&f[..f.len() - 2]).to_be_bytes() == f[f.len() - 2..]);
        self.owed_s -= self.frame_s();
        match good {
            Some(mut f) => {
                f.truncate(f.len() - 2);
                self.stats.ok += 1;
                // the first bit says that the frame stands on its own
                self.ready |= f[0] >> 7 == 1;
                out.push(if self.ready { f } else { Vec::new() });
            }
            None => {
                self.stats.lost += 1;
                self.ready = false;
                out.push(Vec::new());
            }
        }
    }

    fn push(&mut self, sf: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        self.owed_s += SUPER_FRAME_S;
        let Some((payload, borders)) = directory(sf) else {
            self.open = None;
            self.last = [0; 2];
            self.silence(self.usual_s, &mut out);
            return out;
        };
        // a border at the end of the payload before: the frame that was open ends there
        let mut from = 0usize;
        for b in borders {
            let began: Vec<u8> = match b {
                0xFFE | 0xFFF => {
                    let early = 0x1000 - b;
                    let frame = self.open.take().and_then(|mut f| {
                        let n = f.len().checked_sub(early)?;
                        f.truncate(n);
                        Some(f)
                    });
                    self.end(frame, &mut out);
                    self.last[2 - early..].to_vec()
                }
                _ => {
                    let frame = self.open.take().map(|f| [&f[..], &payload[from..b]].concat());
                    self.end(frame, &mut out);
                    from = b;
                    Vec::new()
                }
            };
            self.open = Some(began);
        }
        if let Some(f) = &mut self.open {
            f.extend(&payload[from..]);
            // a frame holds 6144 bits a channel at most: a border was missed
            if f.len() > 2 * 768 + 2 {
                self.open = None;
            }
        }
        if let [.., a, b] = payload {
            self.last = [*a, *b];
        }
        // a frame may take as long as the buffer of the coder allows, so only what is far behind is lost
        self.silence(SUPER_FRAME_S + 2.0 * self.frame_s(), &mut out);
        if out.iter().all(|f| !f.is_empty()) {
            self.usual_s = self.owed_s;
        }
        out
    }

    /// At a border: before the first one there is no frame to end, only its bytes that came too late.
    fn end(&mut self, frame: Option<Vec<u8>>, out: &mut Vec<Vec<u8>>) {
        if frame.is_some() || self.stats.ok + self.stats.lost > 0 {
            self.close(frame, out);
        } else {
            self.owed_s = 0.0;
        }
    }

    /// Fills in for frames that never ended, so that the sound keeps its time: all but `may_s` of what is owed.
    fn silence(&mut self, may_s: f64, out: &mut Vec<Vec<u8>>) {
        if self.stats.ok + self.stats.lost == 0 {
            self.owed_s = 0.0;
        }
        while self.owed_s > may_s + 0.5 * self.frame_s() {
            self.close(None, out);
        }
    }
}

/// An audio super frame lasts as long as a multiplex frame.
const SUPER_FRAME_S: f64 = 0.4;

/// The payload of an xHE-AAC super frame and where in it frames begin (5.3.1.1).
fn directory(sf: &[u8]) -> Option<(&[u8], Vec<usize>)> {
    if sf.len() < 4 {
        return None;
    }
    let bits = |b: u8| -> Vec<u8> { (0..8).rev().map(|i| b >> i & 1).collect() };
    // each border says how many there are too, for a header that came broken
    let told = (sf[sf.len() - 1] & 15) as usize;
    let count = if crc8(&bits(sf[0])) == sf[1] { (sf[0] >> 4) as usize } else { told };
    let end = sf.len().checked_sub(2 * count).filter(|&e| e >= 2)?;
    let payload = &sf[2..end];
    // the first border comes last
    let entries: Vec<usize> = sf[end..].chunks_exact(2).rev().map(|c| u16::from_be_bytes([c[0], c[1]]) as usize).collect();
    let borders: Vec<usize> = entries.iter().map(|e| e >> 4).collect();
    let late = borders.first().is_some_and(|&b| b >= 0xFFE) as usize;
    let sound = entries.iter().all(|e| e & 15 == count)
        && borders[late..].windows(2).all(|w| w[0] < w[1])
        && borders[late..].iter().all(|&b| b < payload.len());
    sound.then_some((payload, borders))
}

/// Fields of a configuration or a frame, one bit a byte, copied from one form to the other.
pub(crate) struct Fields<'a> {
    pub from: &'a [u8],
    pub at: usize,
}

impl Fields<'_> {
    pub fn get(&mut self, n: usize) -> Option<u64> {
        let v = self.from.get(self.at..self.at + n).map(take);
        self.at += n;
        v
    }

    /// Any number of bits; what they say is only told of 64.
    pub fn copy(&mut self, to: &mut Vec<u8>, n: usize) -> Option<u64> {
        to.extend(self.from.get(self.at..self.at + n)?);
        self.get(n)
    }

    /// A number in fields of growing size, the next one there when the last is full of ones.
    fn number(&mut self, sizes: &[usize]) -> Option<u64> {
        let mut sum = 0;
        for &n in sizes {
            let v = self.get(n)?;
            sum += v;
            if v < (1 << n) - 1 {
                break;
            }
        }
        Some(sum)
    }
}

fn push_number(to: &mut Vec<u8>, mut v: u64, sizes: &[usize]) {
    for &n in sizes {
        let most = (1u64 << n) - 1;
        push_bits(to, v.min(most), n);
        if v < most {
            break;
        }
        v -= most;
    }
}

/// MPEG's AudioSpecificConfig with a UsacConfig (ISO/IEC 23003-3), out of the static configuration that DRM sends in the
/// SDC (5.3.2): the same fields, those that never change in DRM left out. And the samples a frame gives.
fn usac_config(info: &AudioInfo) -> Option<(Vec<u8>, u32)> {
    // the indices of a rate: MPEG-4's, in 4 bits, and USAC's, in 5; the last index says that the rate itself follows
    const RATES: [u32; 13] = [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350];
    const MORE: [(u32, u64); 3] = [(38_400, 0x12), (19_200, 0x17), (9_600, 0x1B)];
    let bits: Vec<u8> = info.config.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect();
    let mut from = Fields { from: &bits, at: 0 };
    let stereo = info.stereo()?;
    let rate = info.sample_rate()?;
    let channels = 1 + stereo as u64;
    let mut out = Vec::new();
    // the object type, 42, needs the long form; the rate is that of the sound that comes out
    push_bits(&mut out, 31, 5);
    push_bits(&mut out, 42 - 32, 6);
    let index = RATES.iter().position(|&r| r == rate).map(|i| i as u64);
    match index {
        Some(i) => push_bits(&mut out, i, 4),
        None => push_bits(&mut out, 15 << 24 | rate as u64, 28),
    }
    push_bits(&mut out, channels, 4);
    push_bits(&mut out, index.or(MORE.iter().find(|m| m.0 == rate).map(|m| m.1))?, 5);
    let length = from.get(2)? + 1;
    push_bits(&mut out, length, 3);
    push_bits(&mut out, channels, 5);

    let mut first = Vec::new();
    push_bits(&mut first, stereo as u64, 2); // a single channel, or a pair
    push_bits(&mut first, 0, 1); // no time warping
    from.copy(&mut first, 1)?; // noise filling
    if length >= 2 {
        // SBR: three tools, where its band begins and ends, and two groups of settings that may be left out
        from.copy(&mut first, 3 + 8)?;
        let (some, more) = (from.copy(&mut first, 1)?, from.copy(&mut first, 1)?);
        from.copy(&mut first, 5 * some as usize + 6 * more as usize)?;
        let pair = if stereo { from.copy(&mut first, 2)? } else { 0 };
        if pair > 0 {
            // MPEG Surround for two channels
            from.copy(&mut first, 6)?;
            push_bits(&mut first, 3 * from.get(1)?, 2);
            push_bits(&mut first, 0, 2); // the decorrelator
            from.copy(&mut first, 2)?;
            let phases = from.copy(&mut first, 1)?;
            from.copy(&mut first, 5 * phases as usize)?;
            from.copy(&mut first, if pair > 1 { 6 } else { 0 })?;
        }
    }
    let others = from.number(&[2, 4, 8])?;
    push_number(&mut out, others.max(1), &[4, 8, 16]);
    out.extend(first);
    if others == 0 {
        // Stations send bytes that only fill a frame up, and don't say so. Without this a decoder takes them for damage;
        // where there are none, the bit that would announce them is one of the zeros that end the frame.
        push_bits(&mut out, 3 << 10, 12);
    }
    for _ in 0..others {
        // extensions, such as MPEG Surround for more channels
        push_bits(&mut out, 3, 2);
        let kind = from.number(&[4, 8, 16])?;
        push_number(&mut out, kind, &[4, 8, 16]);
        let len = from.number(&[4, 8, 16])?;
        push_number(&mut out, len, &[4, 8, 16]);
        if from.copy(&mut out, 1)? == 1 {
            let usual = from.number(&[8, 16])?;
            push_number(&mut out, usual, &[8, 16]);
        }
        from.copy(&mut out, 1)?;
        for _ in 0..len {
            from.copy(&mut out, 8)?;
        }
    }
    // what the configuration may be extended by changes nothing in the sound
    push_bits(&mut out, 0, 1);
    out.resize(out.len().next_multiple_of(8), 0);
    Some((bytes(&out), [1024, 2048, 2048, 4096][length as usize - 1]))
}

// ---------- the text message ----------

/// Bytes at the end of a stream that belong to the text message, when it has one (6.5).
pub(crate) const TEXT: usize = 4;

/// The text message out of the four bytes that each multiplex frame has for it: segments of up to 16 characters, each
/// after four bytes of ones, with a header and a CRC.
#[derive(Default)]
pub(crate) struct TextMessage {
    /// The segment being put together, from its start on.
    segment: Option<Vec<u8>>,
    toggle: Option<u8>,
    segments: [Option<Vec<u8>>; 8],
    last: Option<usize>,
    pub text: Option<String>,
}

impl TextMessage {
    pub fn push(&mut self, bytes: &[u8]) {
        if bytes == [0xFF; TEXT] {
            self.segment = Some(Vec::new());
            return;
        }
        let Some(s) = &mut self.segment else { return };
        s.extend(bytes);
        let command = s[0] >> 4 & 1 == 1;
        let n = match (command, s[0] & 15) {
            (false, n) => n as usize + 1,
            (true, 2) => (s[1] & 15) as usize + 1, // labels for parts of the text
            (true, _) => 0,
        };
        if s.len() < 2 + n + 2 {
            return;
        }
        let s = self.segment.take().unwrap_or_default();
        if fib_crc(&s[..2 + n]).to_be_bytes() == s[2 + n..4 + n] {
            self.done(&s[..2 + n], command);
        }
    }

    fn done(&mut self, s: &[u8], command: bool) {
        if command {
            if s[0] & 15 == 1 {
                *self = TextMessage { text: Some(String::new()), ..Default::default() };
            }
            return;
        }
        let toggle = s[0] >> 7;
        let (first, last) = (s[0] >> 6 & 1 == 1, s[0] >> 5 & 1 == 1);
        let i = if first { 0 } else { (s[1] >> 4 & 7) as usize };
        if self.toggle != Some(toggle) {
            self.toggle = Some(toggle);
            self.segments = Default::default();
            self.last = None;
        }
        self.segments[i] = Some(s[2..].to_vec());
        if last {
            self.last = Some(i);
        }
        if let Some(n) = self.last
            && let Some(all) = self.segments[..=n].iter().cloned().collect::<Option<Vec<_>>>()
        {
            let text = String::from_utf8_lossy(&all.concat()).into_owned();
            // control characters: line breaks and hyphens for narrow displays
            let plain: String = text.chars().map(|c| if c == '\n' || c == '\u{B}' { ' ' } else { c }).filter(|c| !c.is_control()).collect();
            self.text = Some(plain.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
}

/// The four bytes of each multiplex frame that say `text`, of up to 128 characters.
pub(crate) fn text_message(text: &str) -> Vec<[u8; TEXT]> {
    let segments: Vec<&[u8]> = text.as_bytes().chunks(16).collect();
    let mut out = Vec::new();
    for (i, s) in segments.iter().enumerate() {
        let (first, last) = ((i == 0) as u8, (i + 1 == segments.len()) as u8);
        let mut b = vec![first << 6 | last << 5 | (s.len() - 1) as u8, if i == 0 { 0xF0 } else { (i as u8) << 4 }];
        b.extend(*s);
        b.extend(fib_crc(&b).to_be_bytes());
        out.push([0xFF; TEXT]);
        out.extend(b.chunks(TEXT).map(|c| std::array::from_fn(|i| c.get(i).copied().unwrap_or(0))));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::drm::Rng;

    /// xHE-AAC with one channel at 24 kHz: frames of 1024 samples without SBR, noise filling, no extensions.
    pub(crate) fn plain_usac() -> AudioInfo {
        AudioInfo { stream: 0, coding: 3, sbr: false, audio_mode: 0, rate: 4, text: true, config: vec![0b0010_0000] }
    }

    /// Made-up frames (nothing decodes them) that fill super frames of `len` bytes: the first and every eighth stand on
    /// their own.
    pub(crate) fn frames(n: usize, len: usize, r: &mut Rng) -> Vec<Vec<u8>> {
        // each takes two bytes for its CRC and two for its border, and 9.375 of them last 400 ms
        let each = (len - 2) as f64 / 9.375 - 4.0;
        let mut any = |i: usize| -> Vec<u8> {
            let size = (each * (i + 1) as f64) as usize - (each * i as f64) as usize;
            (0..size + [0, 9, 4, 0, 7][i % 5] - [8, 0, 0, 12, 0][i % 5]).map(|_| r.below(256) as u8).collect()
        };
        let mut out: Vec<Vec<u8>> = (0..n).map(&mut any).collect();
        for (i, f) in out.iter_mut().enumerate() {
            f[0] = f[0] & 0x7F | ((i % 8 == 0) as u8) << 7;
        }
        out
    }

    /// Super frames of `len` bytes that carry the frames one after another (5.3.1).
    pub(crate) fn super_frames(frames: &[Vec<u8>], len: usize) -> Vec<Vec<u8>> {
        let mut all = Vec::new();
        let mut begins = Vec::new();
        for f in frames {
            begins.push(all.len());
            all.extend(f);
            all.extend(fib_crc(f).to_be_bytes());
        }
        let mut out = Vec::new();
        let (mut at, mut told) = (0, 0);
        while at + len < all.len() {
            // as many borders as fit; one that its own entry would push out is told in the next super frame
            let inside = |count: usize| begins[told..].iter().take_while(|&&b| b < at + len - 2 - 2 * count).count();
            let count = (0..16).find(|&c| inside(c) <= c).map(|c| if inside(c) < c { c - 1 } else { c }).unwrap();
            let payload = &all[at..at + len - 2 - 2 * count];
            let head = (count as u8) << 4;
            let mut sf = vec![head, crc8(&(0..8).rev().map(|i| head >> i & 1).collect::<Vec<u8>>())];
            sf.extend(payload);
            for b in begins[told..told + count].iter().rev() {
                let border = if *b < at { 0x1000 - (at - b) } else { b - at };
                sf.extend(((border as u16) << 4 | count as u16).to_be_bytes());
            }
            assert_eq!(sf.len(), len);
            out.push(sf);
            at += payload.len();
            told += count;
        }
        out
    }

    #[test]
    fn finds_the_frames_of_xhe_aac_across_the_super_frames() {
        let mut r = Rng(0xDEAD_1234);
        let mut late = 0;
        for len in [300, 301, 452, 997] {
            let sent = frames(400, len, &mut r);
            let mut usac = Usac::new(&plain_usac()).unwrap();
            let all = super_frames(&sent, len);
            late += all.iter().filter(|sf| directory(sf).unwrap().1.first().is_some_and(|&b| b >= 0xFFE)).count();
            let out: Vec<Vec<u8>> = all.iter().flat_map(|sf| usac.push(sf)).collect();
            assert!(out.len() > 300 && usac.stats.lost == 0, "{len}: {} {:?}", out.len(), usac.stats);
            assert_eq!(out, sent[..out.len()]);
        }
        assert!(late > 0, "no border was told late");
    }

    #[test]
    fn a_broken_super_frame_is_silence_for_as_long_as_it_lasts() {
        let mut r = Rng(0x55AA_1234);
        let sent = frames(200, 455, &mut r);
        let mut all = super_frames(&sent, 455);
        for sf in &mut all[5..7] {
            sf.iter_mut().for_each(|b| *b = r.below(256) as u8);
        }
        let mut usac = Usac::new(&plain_usac()).unwrap();
        let out: Vec<Vec<u8>> = all.iter().flat_map(|sf| usac.push(sf)).collect();
        let gone = out.iter().filter(|f| f.is_empty()).count();
        assert!((18..=30).contains(&gone), "{gone}");
        // what plays is what was sent, and begins again with a frame that stands on its own
        assert!(out.iter().filter(|f| !f.is_empty()).all(|f| sent.contains(f)));
        let again = out.iter().rposition(|f| f.is_empty()).unwrap() + 1;
        assert_eq!(out[again][0] >> 7, 1);
        // the sound keeps its time
        let place = sent.iter().position(|f| *f == out[again]).unwrap();
        assert!(place.abs_diff(again) <= 1, "{again} for {place}");
    }

    #[test]
    fn writes_the_configuration_as_mpeg_does() {
        // one channel, 24 kHz, no SBR, noise filling, and the element that stations don't announce
        let (config, samples) = usac_config(&plain_usac()).unwrap();
        let bits: Vec<u8> = config.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect();
        let mut from = Fields { from: &bits, at: 0 };
        let mut read = |all: &[usize]| all.iter().map(|&n| from.get(n).unwrap()).collect::<Vec<u64>>();
        // the object type, the rate, the channels; the rate again, the frame's length, the channels
        assert_eq!(read(&[5, 6, 4, 4, 5, 3, 5]), [31, 10, 6, 1, 6, 1, 1]);
        // two elements: a channel without time warping, with noise filling; one that fills
        assert_eq!(read(&[4, 2, 1, 1, 2, 4, 4, 1, 1]), [1, 0, 0, 1, 3, 0, 0, 0, 0]);
        assert_eq!(samples, 1024);
        // a configuration cut short is none
        assert!(usac_config(&AudioInfo { config: vec![0b0110_0000], ..plain_usac() }).is_none());
    }

    #[test]
    fn puts_the_text_together() {
        let mut t = TextMessage::default();
        let said = "Fictive Radio: a talk about antennas\nand the weather";
        let mut pieces = text_message(said);
        // joined in the middle, and one segment broken the first time
        for p in &pieces[3..] {
            t.push(p);
        }
        assert_eq!(t.text, None);
        pieces[2][1] ^= 4;
        for p in &pieces {
            t.push(p);
        }
        assert_eq!(t.text, None);
        pieces[2][1] ^= 4;
        for p in &pieces {
            t.push(p);
        }
        assert_eq!(t.text.as_deref(), Some("Fictive Radio: a talk about antennas and the weather"));
    }
}
