//! Watching a programme of a digital TV multiplex: the PES packets of its streams, of its HEVC video the access units
//! a browser's decoder takes, with the codec string it asks for, and its AC-3 or E-AC-3 sound decoded (`eac3`).

use std::collections::VecDeque;

use crate::mpeg_ts::PACKET;

/// One PES packet: its presentation time in 90 kHz ticks, if it has one, and what it carries.
pub struct PesPacket {
    pub pts: Option<u64>,
    pub data: Vec<u8>,
}

/// Joins the TS packets of one elementary stream into PES packets. A packet lost on the way drops the PES packet it
/// belonged to: a decoder takes a whole access unit or none.
#[derive(Default)]
pub struct Pes {
    buf: Vec<u8>,
    cc: Option<u8>,
    open: bool,
}

impl Pes {
    /// One TS packet of the stream; the PES packets it completed.
    pub fn push(&mut self, p: &[u8], out: &mut Vec<PesPacket>) {
        if p.len() < PACKET || p[0] != 0x47 || p[1] & 0x80 != 0 {
            self.open = false;
            return;
        }
        let start = p[1] & 0x40 != 0;
        let (afc, cc) = (p[3] >> 4 & 3, p[3] & 15);
        if afc & 1 == 0 || p[3] & 0xC0 != 0 {
            return;
        }
        if self.cc == Some(cc) {
            return; // a repeated packet
        }
        if self.cc.is_some_and(|c| (c + 1) & 15 != cc) {
            self.open = false;
        }
        self.cc = Some(cc);
        let at = if afc & 2 != 0 { 5 + p[4] as usize } else { 4 };
        let Some(pay) = p.get(at..PACKET) else { return };
        if start {
            if self.open {
                out.extend(parse(&self.buf));
            }
            self.buf.clear();
            self.open = true;
        }
        if !self.open {
            return;
        }
        self.buf.extend_from_slice(pay);
        // a PES packet that says how long it is ends there; video's usually say 0 and end where the next begins
        if self.buf.len() >= 6 {
            let len = u16::from_be_bytes([self.buf[4], self.buf[5]]) as usize;
            if len != 0 && self.buf.len() >= 6 + len {
                out.extend(parse(&self.buf[..6 + len]));
                self.buf.clear();
                self.open = false;
            }
        }
    }
}

/// A whole PES packet's time stamp and contents.
fn parse(b: &[u8]) -> Option<PesPacket> {
    if b.len() < 9 || b[..3] != [0, 0, 1] {
        return None;
    }
    let pts = (b[7] & 0x80 != 0 && b.len() >= 14).then(|| {
        (b[9] as u64 >> 1 & 7) << 30 | (b[10] as u64) << 22 | (b[11] as u64 >> 1) << 15 | (b[12] as u64) << 7 | b[13] as u64 >> 1
    });
    Some(PesPacket { pts, data: b.get(9 + b[8] as usize..)?.to_vec() })
}

/// The NAL units of an Annex B byte stream, without their start codes.
pub fn nal_units(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= b.len() {
        if b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends: Vec<usize> = starts.iter().skip(1).map(|&s| s - 3).chain([b.len()]).collect();
    starts.into_iter().zip(ends).map(move |(s, e)| {
        // a four-byte start code leaves a zero behind the unit before it
        let mut e = e;
        while e > s && b[e - 1] == 0 {
            e -= 1;
        }
        &b[s..e]
    })
}

/// The HEVC NAL unit type (H.265 clause 7.4.2.2).
fn hevc_type(nal: &[u8]) -> Option<u8> {
    nal.first().map(|h| h >> 1 & 0x3F)
}

/// An HEVC access unit with an IRAP picture (NAL unit types 16 to 23), where decoding may begin.
pub fn hevc_key(au: &[u8]) -> bool {
    nal_units(au).any(|n| hevc_type(n).is_some_and(|t| (16..=23).contains(&t)))
}

/// The codec string of an HEVC stream (ISO/IEC 14496-15 annex E) from its sequence parameter set, as WebCodecs takes
/// it: "hev1", the profile, its compatibility flags, the tier and level, the constraint flags.
pub fn hevc_codec(au: &[u8]) -> Option<String> {
    let sps = nal_units(au).find(|n| hevc_type(n) == Some(33))?;
    // the emulation prevention bytes out of what the profile, tier and level take
    let mut r = Vec::new();
    let mut zeros = 0;
    for &v in sps.get(2..)? {
        if zeros >= 2 && v == 3 {
            zeros = 0;
            continue;
        }
        zeros = if v == 0 { zeros + 1 } else { 0 };
        r.push(v);
        if r.len() == 13 {
            break;
        }
    }
    // after the VPS id, the sub-layers and the nesting flag (one byte): the general profile, tier and level
    let ptl = r.get(1..13)?;
    let space = ["", "A", "B", "C"][(ptl[0] >> 6) as usize];
    let tier = if ptl[0] & 0x20 != 0 { "H" } else { "L" };
    let compat = u32::from_be_bytes([ptl[1], ptl[2], ptl[3], ptl[4]]).reverse_bits();
    let mut cons: Vec<u8> = ptl[5..11].to_vec();
    while cons.last() == Some(&0) {
        cons.pop();
    }
    let mut s = format!("hev1.{space}{}.{compat:X}.{tier}{}", ptl[0] & 0x1F, ptl[11]);
    for c in cons {
        s.push_str(&format!(".{c:X}"));
    }
    Some(s)
}

/// An access unit of the watched programme's video, as a browser's decoder takes it.
pub struct Unit {
    /// Presentation time, µs, unwrapped from the 33-bit clock.
    pub pts_us: Option<i64>,
    /// Decoding may begin here.
    pub key: bool,
    pub data: Vec<u8>,
}

/// The 33-bit presentation clock of 90 kHz in µs, unwrapped: it wraps every 26.5 hours.
#[derive(Default)]
struct Clock {
    last: Option<u64>,
    wraps: i64,
}

impl Clock {
    fn us(&mut self, t: u64) -> i64 {
        if self.last.is_some_and(|l| l > t + (1 << 32)) {
            self.wraps += 1;
        }
        self.last = Some(t);
        ((t as i64 + (self.wraps << 33)) * 100) / 9
    }
}

/// The PES packets of `pid` among TS packets of the multiplex.
fn pes_of(pes: &mut Pes, pid: u16, packets: &[u8]) -> Vec<PesPacket> {
    let mut out = Vec::new();
    for p in packets.chunks_exact(PACKET) {
        if (p[1] as u16 & 0x1F) << 8 | p[2] as u16 == pid {
            pes.push(p, &mut out);
        }
    }
    out
}

/// The video of one programme, from the packets of its PID to access units.
pub struct Video {
    pub pid: u16,
    /// The stream type's name ("HEVC").
    pub kind: &'static str,
    pes: Pes,
    /// The codec string, once a sequence parameter set came by.
    pub codec: Option<String>,
    clock: Clock,
}

impl Video {
    pub fn new(pid: u16, kind: &'static str) -> Video {
        Video { pid, kind, pes: Pes::default(), codec: None, clock: Clock::default() }
    }

    /// TS packets of the multiplex, one after another: the access units of this PID they completed.
    pub fn push(&mut self, packets: &[u8]) -> Vec<Unit> {
        pes_of(&mut self.pes, self.pid, packets)
            .into_iter()
            .map(|p| {
                if self.kind == "HEVC" && self.codec.is_none() {
                    self.codec = hevc_codec(&p.data);
                }
                let pts_us = p.pts.map(|t| self.clock.us(t));
                Unit { pts_us, key: self.kind == "HEVC" && hevc_key(&p.data), data: p.data }
            })
            .collect()
    }
}

/// A stretch of the watched programme's sound: one sync frame decoded.
pub struct Sound {
    /// Presentation time of its first sample, µs, unwrapped from the 33-bit clock.
    pub pts_us: Option<i64>,
    pub rate: u32,
    /// Stereo, left and right interleaved.
    pub samples: Vec<f32>,
}

/// The sound of one programme, AC-3 or E-AC-3, from the packets of its PID to PCM. The elementary stream is cut into
/// sync frames wherever the PES packets end; a PES packet's time stamp belongs to the first frame that begins in it
/// (ISO/IEC 13818-1, 2.4.3.7), and the frames after that one follow on at 256 samples a block.
pub struct Audio {
    pub pid: u16,
    /// The stream type's name ("E-AC-3", "AC-3").
    pub kind: &'static str,
    pes: Pes,
    /// The elementary stream not yet cut, and where its first byte is in the whole stream.
    buf: Vec<u8>,
    at: u64,
    /// Where in the stream each PES packet with a time stamp began, and the stamp.
    marks: VecDeque<(u64, u64)>,
    /// Where the last frame ended, and when the next begins (µs).
    end: Option<u64>,
    next_us: Option<f64>,
    clock: Clock,
    dec: crate::eac3::Decoder,
    /// Frames decoded, and those dropped: broken (a failed CRC), or using what the decoder does not decode.
    pub frames: u32,
    pub dropped: u32,
}

impl Audio {
    pub fn new(pid: u16, kind: &'static str) -> Audio {
        Audio { pid, kind, pes: Pes::default(), buf: Vec::new(), at: 0, marks: VecDeque::new(), end: None,
            next_us: None, clock: Clock::default(), dec: crate::eac3::Decoder::new(), frames: 0, dropped: 0 }
    }

    /// TS packets of the multiplex, one after another: the sound of the frames of this PID they completed.
    pub fn push(&mut self, packets: &[u8]) -> Vec<Sound> {
        let mut out = Vec::new();
        for p in pes_of(&mut self.pes, self.pid, packets) {
            if let Some(t) = p.pts {
                self.marks.push_back((self.at + self.buf.len() as u64, t));
            }
            self.buf.extend_from_slice(&p.data);
            self.cut(&mut out);
        }
        out
    }

    fn cut(&mut self, out: &mut Vec<Sound>) {
        let mut i = 0;
        loop {
            while i + 1 < self.buf.len() && self.buf[i..i + 2] != [0x0B, 0x77] {
                i += 1;
            }
            if i + 8 > self.buf.len() {
                break;
            }
            let Some(info) = crate::eac3::info(&self.buf[i..]) else {
                i += 1;
                continue;
            };
            if i + info.len > self.buf.len() {
                break;
            }
            let (start, at) = (self.at + i as u64, i);
            if !crate::eac3::crc_ok(&self.buf[i..i + info.len], &info) {
                // a frame broken on the way, or a sync word that was none: look for the next
                if self.end == Some(start) && info.primary() {
                    // where the next one was due: its time goes with it, as the header of a broken frame most
                    // likely still says how long it was
                    self.dropped += 1;
                    self.time(start, &info);
                }
                i += 1;
                continue;
            }
            i += info.len;
            if self.end != Some(start) {
                // what was lost leaves no overlap to add
                self.dec.reset();
            }
            self.end = Some(start + info.len as u64);
            if !info.primary() {
                continue;
            }
            let t = self.time(start, &info);
            match self.dec.decode(&self.buf[at..at + info.len]) {
                Some(pcm) => {
                    self.frames += 1;
                    out.push(Sound { pts_us: t.map(|t| t.round() as i64), rate: pcm.rate, samples: pcm.samples });
                }
                None => self.dropped += 1,
            }
        }
        self.buf.drain(..i);
        self.at += i as u64;
    }

    /// When the frame at `start` in the stream begins (µs): the time stamp of the PES packet it began in, if it is the
    /// first frame there, or else the end of the frame before it.
    fn time(&mut self, start: u64, info: &crate::eac3::Info) -> Option<f64> {
        let mut pts = None;
        while self.marks.front().is_some_and(|m| m.0 <= start) {
            pts = self.marks.pop_front().map(|m| m.1);
        }
        let t = pts.map(|t| self.clock.us(t) as f64).or(self.next_us);
        self.next_us = t.map(|t| t + (info.blocks * crate::eac3::BLOCK) as f64 * 1e6 / info.rate as f64);
        t
    }
}

/// The access units of an HEVC elementary stream in Annex B form, each beginning with its access unit delimiter.
pub fn access_units(b: &[u8]) -> Vec<Vec<u8>> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 4 <= b.len() {
        if b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1 && b[i + 3] >> 1 & 0x3F == 35 {
            // a four-byte start code goes with its unit
            starts.push(if i > 0 && b[i - 1] == 0 { i - 1 } else { i });
            i += 4;
        } else {
            i += 1;
        }
    }
    let ends = starts.iter().skip(1).copied().chain([b.len()]);
    starts.iter().zip(ends).map(|(&s, e)| b[s..e].to_vec()).collect()
}

/// TS packets and PES packets made up (the tests and the demo).
pub mod synth {
    use crate::mpeg_ts::PACKET;

    /// TS packets carrying `pes` on `pid`, continuity counting on from `cc`.
    pub fn packetize(pid: u16, pes: &[u8], cc: &mut u8) -> Vec<u8> {
        let mut out = Vec::new();
        for (i, chunk) in pes.chunks(184).enumerate() {
            let mut p = vec![0x47, (i == 0) as u8 * 0x40 | (pid >> 8) as u8, pid as u8];
            if chunk.len() == 184 {
                p.push(0x10 | *cc);
            } else {
                // adaptation field stuffing fills the last packet
                let fill = 184 - chunk.len() - 1;
                p.push(0x30 | *cc);
                p.push(fill as u8);
                if fill > 0 {
                    p.push(0);
                    p.extend(std::iter::repeat_n(0xFF, fill - 1));
                }
            }
            p.extend_from_slice(chunk);
            assert_eq!(p.len(), PACKET);
            out.extend(p);
            *cc = (*cc + 1) & 15;
        }
        out
    }

    /// A video PES packet (stream id 0xE0) with a time stamp; its length left open, as video's may be.
    pub fn pes(pts: u64, es: &[u8]) -> Vec<u8> {
        let mut p = vec![0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 5];
        p.extend([0x21 | (pts >> 29 & 0x0E) as u8, (pts >> 22) as u8, (pts >> 14 | 1) as u8, (pts >> 7) as u8, (pts << 1 | 1) as u8]);
        p.extend_from_slice(es);
        p
    }

    /// An AC-3 or E-AC-3 PES packet: private_stream_1 (0xBD), as DVB carries them (ETSI TS 101 154, annex C), with
    /// its length.
    pub fn audio_pes(pts: u64, es: &[u8]) -> Vec<u8> {
        let mut p = pes(pts, es);
        p[3] = 0xBD;
        let len = (p.len() - 6) as u16;
        p[4..6].copy_from_slice(&len.to_be_bytes());
        p
    }


    /// An access unit: an access unit delimiter, an SPS of Main profile level 4 (made up after it), an IDR slice
    /// with `len` bytes, or a trailing picture.
    pub fn access_unit(key: bool, len: usize) -> Vec<u8> {
        let mut au = vec![0, 0, 0, 1, 0x46, 0x01, 0x50];
        if key {
            // SPS: header, VPS id 0 / one sub-layer / nesting, profile space 0 tier 0 Main (1), compat Main and Main 10,
            // progressive and frame only, level 120, and some of the rest; 00 00 03 inside to be skipped
            au.extend([0, 0, 1, 0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x78, 0xA0]);
            au.extend([0, 0, 1, 0x26, 0x01]);
        } else {
            au.extend([0, 0, 1, 0x02, 0x01]);
        }
        au.extend((0..len).map(|i| (i % 251 + 1) as u8));
        au
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;

    #[test]
    fn video_units_come_out_of_packets_with_time_keys_and_codec() {
        let mut cc = 3;
        let mut ts = Vec::new();
        let aus = [(true, 3000), (false, 900), (false, 184 - 14 - 12), (true, 5000), (false, 10)];
        for (i, &(key, len)) in aus.iter().enumerate() {
            ts.extend(packetize(0x101, &pes(8_589_934_000 + 3600 * i as u64, &access_unit(key, len)), &mut cc));
            // another stream between
            ts.extend(packetize(0x102, &pes(0, &[9; 300]), &mut 0));
        }
        let mut v = Video::new(0x101, "HEVC");
        // fed in odd pieces, as the streams hand them on
        let mut units = Vec::new();
        for piece in ts.chunks(PACKET * 7) {
            units.extend(v.push(piece));
        }
        // the last one ends only where the next would begin
        assert_eq!(units.len(), aus.len() - 1);
        for (u, (i, &(key, len))) in units.iter().zip(aus.iter().enumerate()) {
            assert_eq!(u.data, access_unit(key, len), "unit {i}");
            assert_eq!(u.key, key, "unit {i}");
        }
        // the 33-bit clock wrapped between the first and the second
        let t: Vec<i64> = units.iter().map(|u| u.pts_us.unwrap()).collect();
        assert!(t.windows(2).all(|w| w[1] - w[0] == 40_000), "{t:?}");
        assert_eq!(v.codec.as_deref(), Some("hev1.1.6.L120.90"));
    }

    #[test]
    fn a_lost_packet_drops_its_unit_only() {
        let mut cc = 0;
        let mut ts = Vec::new();
        for i in 0..4u64 {
            ts.extend(packetize(0x100, &pes(9000 * i, &access_unit(i == 0, 1500)), &mut cc));
        }
        // the third packet of the second unit (each unit takes 9 packets)
        let lost = 9 + 2;
        ts.drain(lost * PACKET..(lost + 1) * PACKET);
        let mut v = Video::new(0x100, "HEVC");
        let units = v.push(&ts);
        let times: Vec<i64> = units.iter().map(|u| u.pts_us.unwrap()).collect();
        assert_eq!(times, [0, 200_000]);
    }

    /// The demo's E-AC-3 frames (scripts/tv_demo_clip.py) two to a PES packet, which is stamped for the first: every
    /// frame keeps its time, also around one broken on the way, which is dropped.
    #[test]
    fn sound_frames_keep_their_times_around_a_broken_one() {
        let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/tv-eac3.bin")).unwrap();
        let n = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
        let mut es = &data[4..4 + n];
        let mut frames = Vec::new();
        while let Some(i) = crate::eac3::info(es) {
            frames.push(es[..i.len].to_vec());
            es = &es[i.len..];
        }
        let frames = &mut frames[..12];
        // the second frame of the third packet, then the first of the fifth
        for k in [5, 8] {
            let l = frames[k].len();
            frames[k][l / 2] ^= 0x10;
        }
        let (mut ts, mut cc) = (Vec::new(), 0);
        for (j, pair) in frames.chunks(2).enumerate() {
            ts.extend(packetize(0x112, &audio_pes(90_000 + 2880 * 2 * j as u64, &pair.concat()), &mut cc));
        }
        let mut a = Audio::new(0x112, "E-AC-3");
        let mut out = Vec::new();
        for piece in ts.chunks(PACKET * 5) {
            out.extend(a.push(piece));
        }
        // the last frame ends only where the next would begin, so it may wait
        let t: Vec<i64> = out.iter().map(|s| s.pts_us.unwrap()).collect();
        let want: Vec<i64> = (0..12).filter(|k| ![5, 8].contains(k)).map(|k| 1_000_000 + 32_000 * k).collect();
        assert_eq!(&want[..t.len()], &t[..], "{t:?}");
        assert!(t.len() >= 9 && a.dropped == 2, "{} decoded, {} dropped", t.len(), a.dropped);
    }
}
