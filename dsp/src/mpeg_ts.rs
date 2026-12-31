//! MPEG transport stream, as DVB-T, DVB-T2, ISDB-T, ATSC and DTMB carry it: packets, PSI sections and the service
//! information that names what a multiplex carries.
//!
//! [`Demux`] takes 188-byte packets and keeps what the tables say: the services of the multiplex with their names
//! and providers (SDT), the kind of each elementary stream (PMT), the network's name (NIT), the title of what each
//! service is showing (EIT present/following) and the broadcaster's clock (TDT). In North America, Korea and wherever
//! else ATSC is used, the names and the channels' numbers are in a table of their own (the TVCT of ATSC A/65). The guide
//! for the coming days goes to [`Guide`](crate::epg::Guide). Every section with a CRC is checked.
//! Names are decoded from the character tables of EN 300 468 annex A: ISO/IEC 6937, the parts of ISO/IEC 8859 in use
//! for broadcast, UCS-2 and UTF-8. China's stations send theirs in GB 2312 without saying so.

use serde::Serialize;
use std::collections::BTreeMap;

use crate::epg::Guide;
use crate::tv_text::Text;

pub const PACKET: usize = 188;
/// Where ATSC sends its tables (A/65).
const PSIP: u16 = 0x1FFB;

/// What the tables of a multiplex said.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Summary {
    pub ts_id: Option<u16>,
    pub original_network_id: Option<u16>,
    pub network_id: Option<u16>,
    pub network_name: Option<String>,
    /// Ordered by service ID.
    pub services: Vec<Service>,
    /// From the TDT, or ATSC's STT, in seconds since 1970.
    pub utc: Option<u64>,
    /// The region's offset from UTC in minutes, from the TOT; None when no TOT came.
    pub local_offset_min: Option<i32>,
    pub packets: u32,
    /// Packets the demodulator flagged as broken, and continuity counters that skipped.
    pub errors: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Service {
    pub id: u16,
    pub name: Option<String>,
    pub provider: Option<String>,
    /// service_type of EN 300 468 table 87: 0x01 and 0x16..0x1F are television, 0x02 and 0x0A radio.
    pub kind: Option<u8>,
    /// From the PMT, in its order.
    pub streams: Vec<&'static str>,
    /// Title of the event the EIT says is on now.
    pub now: Option<String>,
    /// Title of the event the EIT says is on next.
    pub next: Option<String>,
    /// Its channel number from the NIT (logical channel number descriptor), where the broadcaster gives one, or the major
    /// one of ATSC's two.
    pub lcn: Option<u16>,
    /// The minor one: channel 10.2 is lcn 10, minor 2.
    pub minor: Option<u16>,
    /// By the packets of its picture (a radio station's sound), and by the tables until some came. Tables may announce a
    /// conditional access that the packets do without.
    pub scrambled: bool,
}

/// A transport stream cut anywhere, as a demodulator in the radio itself hands it on: finds the packets in it, and what
/// they say.
#[derive(Default)]
pub struct Packets {
    pub demux: Demux,
    buf: Vec<u8>,
    /// Packets begin at the front of `buf`.
    found: bool,
    pub good: u32,
    /// Those the demodulator could not put right.
    pub bad: u32,
}

/// Sync bytes a packet apart that tell where packets begin: by chance they would stand so once in 10^12 bytes.
const IN_A_ROW: usize = 5;

impl Packets {
    pub fn push(&mut self, stream: &[u8]) {
        self.buf.extend_from_slice(stream);
        let mut at = 0;
        loop {
            if !self.found {
                let last = self.buf.len().saturating_sub((IN_A_ROW - 1) * PACKET);
                let start = (at..last).find(|&i| (0..IN_A_ROW).all(|k| self.buf[i + k * PACKET] == 0x47));
                self.found = start.is_some();
                at = start.unwrap_or(at.max(last));
            }
            let Some(p) = self.buf.get(at..at + PACKET).filter(|_| self.found) else { break };
            if p[0] != 0x47 {
                // some bytes were lost: from the next one on
                self.found = false;
                at += 1;
                continue;
            }
            if p[1] & 0x80 == 0 {
                self.good += 1;
            } else {
                self.bad += 1;
            }
            self.demux.push(p);
            at += PACKET;
        }
        self.buf.drain(..at);
    }
}

#[derive(Default)]
struct Assembler {
    buf: Vec<u8>,
    cc: Option<u8>,
    open: bool,
}

#[derive(Default)]
struct Program {
    pmt_pid: u16,
    /// The elementary streams of a kind we know, with their PIDs.
    streams: Vec<(&'static str, u16)>,
    /// Its teletext and subtitles.
    texts: Vec<Text>,
    ca: bool,
}

#[derive(Default)]
struct Named {
    name: Option<String>,
    provider: Option<String>,
    kind: Option<u8>,
    free_ca: bool,
}

/// Collects PSI and SI from packets.
#[derive(Default)]
pub struct Demux {
    pids: BTreeMap<u16, Assembler>,
    programs: BTreeMap<u16, Program>,
    named: BTreeMap<u16, Named>,
    now: BTreeMap<u16, String>,
    next: BTreeMap<u16, String>,
    lcn: BTreeMap<u16, u16>,
    minor: BTreeMap<u16, u16>,
    nit_pid: Option<u16>,
    /// Whether the last packet of each PID was scrambled.
    locked: BTreeMap<u16, bool>,
    s: Summary,
    /// PIDs whose packets are handed on whole (the streams of a programme being watched), and those packets.
    pass: Vec<u16>,
    passed: Vec<u8>,
    /// Text that names no table may be Chinese.
    chinese: bool,
    pub guide: Guide,
}

impl Demux {
    pub fn new() -> Self {
        Demux::default()
    }

    /// For DTMB, China's system.
    pub fn of_dtmb() -> Self {
        Demux { chinese: true, ..Demux::default() }
    }

    fn text(&self, b: &[u8]) -> Option<String> {
        if b.first() == Some(&0x1F) {
            return None; // packed in a way agreed on elsewhere (Britain's Huffman codes)
        }
        let s = if self.chinese && in_gb2312(b) { gb2312(b) } else { dvb_text(b) };
        Some(s).filter(|s| !s.is_empty())
    }

    /// Takes one packet, starting with its sync byte.
    pub fn push(&mut self, p: &[u8]) {
        if p.len() < PACKET || p[0] != 0x47 {
            return;
        }
        self.s.packets += 1;
        if p[1] & 0x80 != 0 {
            self.s.errors += 1;
            return;
        }
        let start = p[1] & 0x40 != 0;
        let pid = (p[1] as u16 & 0x1F) << 8 | p[2] as u16;
        let (afc, cc) = (p[3] >> 4 & 3, p[3] & 15);
        if pid != 0x1FFF && afc & 1 != 0 {
            self.locked.insert(pid, p[3] & 0xC0 != 0);
        }
        if self.pass.contains(&pid) {
            self.passed.extend_from_slice(&p[..PACKET]);
            return;
        }
        if pid == 0x1FFF || afc & 1 == 0 || p[3] & 0xC0 != 0 || !self.wanted(pid) {
            return;
        }
        let mut at = 4;
        if afc & 2 != 0 {
            at += 1 + p[4] as usize;
        }
        if at >= PACKET {
            return;
        }
        let a = self.pids.entry(pid).or_default();
        if a.cc == Some(cc) {
            return; // a repeated packet
        }
        if a.cc.is_some_and(|c| (c + 1) & 15 != cc) {
            self.s.errors += 1;
            a.open = false;
        }
        a.cc = Some(cc);
        let pay = &p[at..PACKET];
        let mut done = Vec::new();
        if start {
            let ptr = pay[0] as usize;
            if 1 + ptr > pay.len() {
                a.open = false;
                return;
            }
            if a.open {
                a.buf.extend_from_slice(&pay[1..1 + ptr]);
                take_sections(&mut a.buf, &mut done);
            }
            a.buf.clear();
            a.buf.extend_from_slice(&pay[1 + ptr..]);
            a.open = true;
        } else if a.open {
            a.buf.extend_from_slice(pay);
        }
        if a.open {
            take_sections(&mut a.buf, &mut done);
        }
        for sec in done {
            self.section(pid, &sec);
        }
    }

    fn wanted(&self, pid: u16) -> bool {
        matches!(pid, 0x00 | 0x10 | 0x11 | 0x12 | 0x14 | PSIP)
            || Some(pid) == self.nit_pid
            || self.guide.wants(pid)
            || self.programs.values().any(|p| p.pmt_pid == pid)
    }

    fn section(&mut self, pid: u16, s: &[u8]) {
        let tid = s[0];
        if s[1] & 0x80 == 0 {
            // short sections: the TDT (time) and the TOT (time plus the region's offset from UTC)
            if pid == 0x14 && (tid == 0x70 || tid == 0x73) && s.len() >= 8 {
                self.s.utc = mjd_utc(&s[3..8]);
                // the TOT carries a CRC and a descriptor loop; 0x58 (local time offset) gives the offset in BCD HHMM
                if tid == 0x73 && crc32_mpeg(s) == 0 {
                    let dll = (s.get(8).copied().unwrap_or(0) as usize & 0x0F) << 8 | s.get(9).copied().unwrap_or(0) as usize;
                    if let Some(d) = s.get(10..(10 + dll).min(s.len())) {
                        if let Some((_, c)) = descriptors(d).find(|&(t, _)| t == 0x58).filter(|(_, c)| c.len() >= 6) {
                            let bcd = |b: u8| (b >> 4) as i32 * 10 + (b & 0x0F) as i32;
                            let mins = bcd(c[4]) * 60 + bcd(c[5]);
                            self.s.local_offset_min = Some(if c[3] & 1 == 1 { -mins } else { mins });
                        }
                    }
                }
            }
            return;
        }
        if s.len() < 12 || crc32_mpeg(s) != 0 || s[5] & 1 == 0 {
            return; // broken, or the next version of a table
        }
        let ext = u16::from_be_bytes([s[3], s[4]]);
        let body = &s[8..s.len() - 4];
        match (pid, tid) {
            (0x00, 0x00) => {
                self.s.ts_id = Some(ext);
                for e in body.chunks_exact(4) {
                    let (prog, p) = (u16::from_be_bytes([e[0], e[1]]), (e[2] as u16 & 0x1F) << 8 | e[3] as u16);
                    if prog == 0 {
                        self.nit_pid = Some(p);
                    } else {
                        self.programs.entry(prog).or_default().pmt_pid = p;
                    }
                }
            }
            (_, 0x02) => {
                let Some(prog) = self.programs.get_mut(&ext).filter(|p| p.pmt_pid == pid) else { return };
                if body.len() < 4 {
                    return;
                }
                let info = (body[2] as usize & 15) << 8 | body[3] as usize;
                let Some(pd) = body.get(4..4 + info) else { return };
                prog.ca = descriptors(pd).any(|(t, _)| t == 0x09);
                prog.streams.clear();
                prog.texts.clear();
                let mut at = 4 + info;
                while at + 5 <= body.len() {
                    let (st, len) = (body[at], (body[at + 3] as usize & 15) << 8 | body[at + 4] as usize);
                    let Some(d) = body.get(at + 5..at + 5 + len) else { break };
                    if descriptors(d).any(|(t, _)| t == 0x09) {
                        prog.ca = true;
                    }
                    let pid = (body[at + 1] as u16 & 0x1F) << 8 | body[at + 2] as u16;
                    if let Some(k) = stream_kind(st, d) {
                        prog.streams.push((k, pid));
                    }
                    if st == 0x06 {
                        prog.texts.extend(crate::tv_text::described(pid, d));
                    }
                    at += 5 + len;
                }
            }
            // ATSC's virtual channels: a name of seven UTF-16 letters, the two numbers and the programme each stands for
            (PSIP, 0xC8) => {
                let mut at = 2;
                for _ in 0..body.get(1).copied().unwrap_or(0) {
                    let Some(c) = body.get(at..at + 32) else { break };
                    at += 32 + ((c[30] as usize & 3) << 8 | c[31] as usize);
                    let program = u16::from_be_bytes([c[24], c[25]]);
                    // a hidden channel is no one's to watch, and an analogue one, or one of another multiplex, has no
                    // programme here
                    if c[26] & 0x10 != 0 || program == 0 || program == 0xFFFF {
                        continue;
                    }
                    let letters = c[..14].chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]]));
                    let name = String::from_utf16_lossy(&letters.take_while(|&u| u != 0).collect::<Vec<_>>());
                    let name = Some(name.trim().to_string()).filter(|n| !n.is_empty());
                    self.lcn.insert(program, (c[14] as u16 & 15) << 6 | c[15] as u16 >> 2);
                    self.minor.insert(program, (c[15] as u16 & 3) << 8 | c[16] as u16);
                    // in DVB's service types: television and radio; the rest go by their streams
                    let kind = match c[27] & 0x3F { 2 => Some(0x01), 3 => Some(0x02), _ => None };
                    let free_ca = c[26] & 0x20 != 0;
                    self.named.insert(program, Named { name, provider: None, kind, free_ca });
                    self.guide.atsc_source(u16::from_be_bytes([c[28], c[29]]), program);
                }
            }
            (PSIP, 0xC7) => self.guide.atsc_tables(body),
            (PSIP, 0xCD) => self.s.utc = self.guide.atsc_time(body).or(self.s.utc),
            (p, 0xCB) if self.guide.wants(p) => self.guide.atsc(p, self.s.ts_id, s),
            (p, 0x40) if p == 0x10 || Some(p) == self.nit_pid => {
                self.s.network_id = Some(ext);
                let len = (body.first().copied().unwrap_or(0) as usize & 15) << 8 | *body.get(1).unwrap_or(&0) as usize;
                if let Some(d) = body.get(2..2 + len) {
                    if let Some((_, n)) = descriptors(d).find(|&(t, _)| t == 0x40) {
                        self.s.network_name = self.text(n);
                    }
                }
                // the transport-stream loop that follows carries each service's channel number (descriptor 0x83); other
                // multiplexes of the network are in it too, and may use the same service ids
                if let Some(ts) = body.get(2 + len..).filter(|t| t.len() >= 2) {
                    let tsl = ((ts[0] as usize & 0x0F) << 8 | ts[1] as usize).min(ts.len() - 2);
                    let mut at = 2;
                    while at + 6 <= 2 + tsl {
                        let dl = (ts[at + 4] as usize & 0x0F) << 8 | ts[at + 5] as usize;
                        let own = self.s.ts_id.is_none_or(|t| t == u16::from_be_bytes([ts[at], ts[at + 1]]));
                        if let Some(d) = ts.get(at + 6..at + 6 + dl).filter(|_| own) {
                            if let Some((_, c)) = descriptors(d).find(|&(t, _)| t == 0x83) {
                                for e in c.chunks_exact(4) {
                                    self.lcn.insert(u16::from_be_bytes([e[0], e[1]]), u16::from_be_bytes([e[2], e[3]]) & 0x03FF);
                                }
                            }
                        }
                        at += 6 + dl;
                    }
                }
            }
            (0x11, 0x42) => {
                if self.s.ts_id.is_some_and(|t| t != ext) {
                    return;
                }
                self.s.original_network_id = Some(u16::from_be_bytes([body[0], body[1]]));
                let mut at = 3;
                while at + 5 <= body.len() {
                    let id = u16::from_be_bytes([body[at], body[at + 1]]);
                    let free_ca = body[at + 3] & 0x10 != 0;
                    let len = (body[at + 3] as usize & 15) << 8 | body[at + 4] as usize;
                    let Some(d) = body.get(at + 5..at + 5 + len) else { break };
                    let mut n = self.named.remove(&id).unwrap_or_default();
                    n.free_ca = free_ca;
                    if let Some((_, sd)) = descriptors(d).find(|&(t, _)| t == 0x48) {
                        if sd.len() >= 2 {
                            let pl = sd[1] as usize;
                            n.kind = Some(sd[0]);
                            n.provider = sd.get(2..2 + pl).and_then(|b| self.text(b));
                            if let Some(&sl) = sd.get(2 + pl) {
                                n.name = sd.get(3 + pl..3 + pl + sl as usize).and_then(|b| self.text(b));
                            }
                        }
                    }
                    self.named.insert(id, n);
                    at += 5 + len;
                }
            }
            (0x12, 0x4E..=0x6F) => {
                let mut guide = std::mem::take(&mut self.guide);
                guide.dvb(s, |b| self.text(b));
                self.guide = guide;
                if tid != 0x4E || s[6] > 1 {
                    return;
                }
                // the present/following table: section 0 is the event on now, section 1 the one on next
                let Some(ev) = body.get(6..) else { return };
                if ev.len() < 12 {
                    return;
                }
                let len = (ev[10] as usize & 15) << 8 | ev[11] as usize;
                let Some(d) = ev.get(12..12 + len) else { return };
                if let Some((_, se)) = descriptors(d).find(|&(t, _)| t == 0x4D) {
                    if let Some(&nl) = se.get(3) {
                        if let Some(t) = se.get(4..4 + nl as usize).and_then(|b| self.text(b)) {
                            if s[6] == 0 { &mut self.now } else { &mut self.next }.insert(ext, t);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Every programme of the PAT has its name from the SDT and the NIT has named the network: more packets would
    /// add nothing but events.
    pub fn complete(&self) -> bool {
        self.s.network_name.is_some()
            && !self.programs.is_empty()
            && self.programs.keys().all(|id| self.named.get(id).is_some_and(|n| n.name.is_some()))
    }

    /// The elementary streams of programme `service` with their PIDs, and whether it is scrambled, once its PMT listed
    /// them: the PAT names a programme before that.
    pub fn streams_of(&self, service: u16) -> Option<(Vec<(&'static str, u16)>, bool)> {
        let p = self.programs.get(&service).filter(|p| !p.streams.is_empty())?;
        Some((p.streams.clone(), self.scrambled(service)))
    }

    /// The programme's teletext and subtitles.
    pub fn texts_of(&self, service: u16) -> Vec<Text> {
        self.programs.get(&service).map(|p| p.texts.clone()).unwrap_or_default()
    }

    fn scrambled(&self, service: u16) -> bool {
        let (n, p) = (self.named.get(&service), self.programs.get(&service));
        let of = |kinds: &[&str]| p?.streams.iter().find(|s| kinds.contains(&s.0)).and_then(|s| self.locked.get(&s.1)).copied();
        of(&PICTURE).or_else(|| of(&SOUND)).unwrap_or_else(|| p.is_some_and(|p| p.ca) || n.is_some_and(|n| n.free_ca))
    }

    /// Hands the packets of `pids` on whole from now on, instead of the ones before.
    pub fn pass(&mut self, pids: &[u16]) {
        self.pass = pids.to_vec();
        self.passed.clear();
    }

    /// The packets handed on since the last call, one after another.
    pub fn take_passed(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.passed)
    }

    /// The multiplex's clock, in seconds since 1970.
    pub fn utc(&self) -> Option<u64> {
        self.s.utc
    }

    /// What the tables have said so far.
    pub fn summary(&self) -> Summary {
        let mut s = self.s.clone();
        let ids: std::collections::BTreeSet<u16> = self.programs.keys().chain(self.named.keys()).copied().collect();
        s.services = ids
            .into_iter()
            .map(|id| {
                let (n, p) = (self.named.get(&id), self.programs.get(&id));
                // ATSC has no table of what is on now
                let atsc = self.s.ts_id.zip(self.s.utc).filter(|_| self.minor.contains_key(&id));
                let (now, next) = atsc.map(|(ts, utc)| self.guide.atsc_now(ts, id, utc)).unwrap_or_default();
                Service {
                    id,
                    name: n.and_then(|n| n.name.clone()),
                    provider: n.and_then(|n| n.provider.clone()),
                    kind: n.and_then(|n| n.kind),
                    streams: p.map(|p| p.streams.iter().map(|s| s.0).collect()).unwrap_or_default(),
                    now: self.now.get(&id).cloned().or(now),
                    next: self.next.get(&id).cloned().or(next),
                    lcn: self.lcn.get(&id).copied(),
                    minor: self.minor.get(&id).copied(),
                    scrambled: self.scrambled(id),
                }
            })
            .collect();
        s
    }
}

/// Moves the whole sections at the front of `buf` to `out`; stuffing ends the packet's sections.
fn take_sections(buf: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
    loop {
        if buf.first() == Some(&0xFF) {
            buf.clear();
            return;
        }
        if buf.len() < 3 {
            return;
        }
        let n = 3 + ((buf[1] as usize & 15) << 8 | buf[2] as usize);
        if buf.len() < n {
            return;
        }
        out.push(buf.drain(..n).collect());
    }
}

/// The descriptors of a loop as (tag, contents).
pub(crate) fn descriptors(d: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (t, n) = (*d.get(at)?, *d.get(at + 1)? as usize);
        let c = d.get(at + 2..at + 2 + n)?;
        at += 2 + n;
        Some((t, c))
    })
}

/// The kinds of [`stream_kind`] that are a programme's picture, and its sound.
const PICTURE: [&str; 5] = ["HEVC", "H.264", "MPEG-2", "AVS", "VVC"];
const SOUND: [&str; 4] = ["E-AC-3", "AC-3", "MPEG audio", "AAC"];

/// What an elementary stream carries, from its stream_type and descriptors; None for data.
fn stream_kind(st: u8, d: &[u8]) -> Option<&'static str> {
    Some(match st {
        0x01 | 0x02 => "MPEG-2",
        0x1B => "H.264",
        0x24 => "HEVC",
        0x33 => "VVC",
        0x42 => "AVS",
        0x03 | 0x04 => "MPEG audio",
        0x0F | 0x11 => "AAC",
        0x81 => "AC-3",
        0x87 => "E-AC-3",
        0x06 => {
            let mut k = None;
            for (t, c) in descriptors(d) {
                k = match t {
                    0x6A => Some("AC-3"),
                    0x7A => Some("E-AC-3"),
                    0x7C => Some("AAC"),
                    0x7F if c.first() == Some(&0x15) => Some("AC-4"),
                    0x56 => Some("teletext"),
                    0x59 => Some("subtitles"),
                    _ => continue,
                };
                break;
            }
            return k;
        }
        _ => return None,
    })
}

/// A 40-bit MJD and BCD time (EN 300 468 annex C) as seconds since 1970.
pub(crate) fn mjd_utc(b: &[u8]) -> Option<u64> {
    let mjd = u16::from_be_bytes([b[0], b[1]]) as u64;
    let bcd = |x: u8| -> Option<u64> { (x >> 4 < 10 && x & 15 < 10).then(|| (x >> 4) as u64 * 10 + (x & 15) as u64) };
    let (h, m, s) = (bcd(b[2])?, bcd(b[3])?, bcd(b[4])?);
    (mjd >= 40587 && h < 24 && m < 60 && s < 61).then(|| (mjd - 40587) * 86400 + h * 3600 + m * 60 + s)
}

/// CRC-32 of ISO/IEC 13818-1 annex A; a whole section with its CRC gives 0.
pub fn crc32_mpeg(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 { crc << 1 ^ 0x04C1_1DB7 } else { crc << 1 };
        }
    }
    crc
}

/// Whether text that names no table reads as GB 2312: ASCII and pairs of high bytes. A rare character is one of GBK's, whose
/// second byte may be a letter, as in an accent of ISO/IEC 6937; so most pairs have to be GB 2312's own.
fn in_gb2312(b: &[u8]) -> bool {
    let mut b = b.iter();
    let (mut pairs, mut rare, mut ok) = (0, 0, true);
    while let Some(&c) = b.next() {
        if c >= 0x80 {
            pairs += 1;
            let second = b.next().copied().unwrap_or(0);
            rare += (second < 0xA1) as u32;
            ok &= (0xA1..=0xF7).contains(&c) && (0x40..=0xFE).contains(&second) && second != 0x7F;
        } else {
            ok &= c >= 0x20;
        }
    }
    ok && pairs > 2 * rare
}

fn gb2312(b: &[u8]) -> String {
    chinese(b).chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

/// The table of the Chinese characters is the browser's.
#[cfg(target_arch = "wasm32")]
fn chinese(b: &[u8]) -> String {
    TextDecoder::new("gb18030").decode(b)
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    type TextDecoder;
    #[wasm_bindgen(constructor)]
    fn new(label: &str) -> TextDecoder;
    #[wasm_bindgen(method)]
    fn decode(this: &TextDecoder, bytes: &[u8]) -> String;
}

/// Outside of a browser the characters stay numbers.
#[cfg(not(target_arch = "wasm32"))]
fn chinese(b: &[u8]) -> String {
    let mut out = String::new();
    let mut b = b.iter();
    while let Some(&c) = b.next() {
        match b.as_slice().first() {
            Some(&d) if c >= 0x80 => {
                out += &format!("<{c:02X}{d:02X}>");
                b.next();
            }
            _ => out.push(c as char),
        }
    }
    out
}

/// Text of EN 300 468 annex A: an optional table selector, then the characters. Control codes are dropped, a line
/// break becomes a space.
pub fn dvb_text(b: &[u8]) -> String {
    let (table, rest): (u8, &[u8]) = match b.first() {
        None => return String::new(),
        Some(&0x10) if b.len() >= 3 => (b[2], &b[3..]),
        Some(&0x13) => return gb2312(&b[1..]),
        Some(&0x15) => return String::from_utf8_lossy(&b[1..]).chars().filter(|c| !c.is_control()).collect(),
        Some(&0x11) => {
            let u: Vec<u16> = b[1..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            return String::from_utf16_lossy(&u).chars().filter(|c| !c.is_control()).collect();
        }
        Some(&c) if c < 0x20 => (
            match c {
                0x01 => 5,
                0x03 => 7,
                0x05 => 9,
                0x0B => 15,
                _ => 0xFF,
            },
            &b[1..],
        ),
        Some(_) => (0, b),
    };
    let upper: Option<&[u16; 96]> = match table {
        2 => Some(&ISO8859_2),
        5 => Some(&ISO8859_5),
        7 => Some(&ISO8859_7),
        9 => Some(&ISO8859_9),
        15 => Some(&ISO8859_15),
        _ => None,
    };
    let mut out = String::new();
    let mut mark: Option<char> = None;
    for &c in rest {
        let ch = match c {
            0x8A => Some(' '),
            0x00..=0x1F | 0x7F..=0x9F => None,
            0x20..=0x7E => Some(c as char),
            _ if table == 1 => char::from_u32(c as u32),
            _ if table == 0 => {
                if (0xC1..=0xCF).contains(&c) {
                    mark = char::from_u32(COMBINING_6937[(c - 0xC1) as usize] as u32).filter(|&m| m != '\0');
                    continue;
                }
                char::from_u32(UPPER_6937[(c - 0xA0) as usize] as u32).filter(|&m| m != '\0')
            }
            _ => upper.and_then(|t| char::from_u32(t[(c - 0xA0) as usize] as u32)).filter(|&m| m != '\u{FFFD}'),
        };
        if let Some(ch) = ch {
            out.push(ch);
            // ISO/IEC 6937 sends the accent first; Unicode puts the combining mark after its letter
            if let Some(m) = mark.take() {
                out.push(m);
            }
        }
    }
    out.trim().to_string()
}

/// Combining marks for 0xC1..0xCF of ISO/IEC 6937 (0 where none).
const COMBINING_6937: [u16; 15] = [
    0x0300, 0x0301, 0x0302, 0x0303, 0x0304, 0x0306, 0x0307, 0x0308, 0, 0x030A, 0x0327, 0, 0x030B, 0x0328, 0x030C,
];

/// 0xA0..0xFF of ISO/IEC 6937 as DVB uses it (0 where unassigned; 0xC1..0xCF are the accents).
const UPPER_6937: [u16; 96] = [
    0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x20AC, 0x00A5, 0, 0x00A7, 0x00A4, 0x2018, 0x201C, 0x00AB,
    0x2190, 0x2191, 0x2192, 0x2193, 0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00D7, 0x00B5, 0x00B6, 0x00B7,
    0x00F7, 0x2019, 0x201D, 0x00BB, 0x00BC, 0x00BD, 0x00BE, 0x00BF, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0x2015, 0x00B9, 0x00AE, 0x00A9, 0x2122, 0x266A, 0x00AC, 0x00A6, 0, 0, 0, 0,
    0x215B, 0x215C, 0x215D, 0x215E, 0x2126, 0x00C6, 0x0110, 0x00AA, 0x0126, 0, 0x0132, 0x013F,
    0x0141, 0x00D8, 0x0152, 0x00BA, 0x00DE, 0x0166, 0x014A, 0x0149, 0x0138, 0x00E6, 0x0111, 0x00F0,
    0x0127, 0x0131, 0x0133, 0x0140, 0x0142, 0x00F8, 0x0153, 0x00DF, 0x00FE, 0x0167, 0x014B, 0x00AD,
];

const ISO8859_2: [u16; 96] = [
    0x00A0, 0x0104, 0x02D8, 0x0141, 0x00A4, 0x013D, 0x015A, 0x00A7, 0x00A8, 0x0160, 0x015E, 0x0164,
    0x0179, 0x00AD, 0x017D, 0x017B, 0x00B0, 0x0105, 0x02DB, 0x0142, 0x00B4, 0x013E, 0x015B, 0x02C7,
    0x00B8, 0x0161, 0x015F, 0x0165, 0x017A, 0x02DD, 0x017E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102,
    0x00C4, 0x0139, 0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E,
    0x0110, 0x0143, 0x0147, 0x00D3, 0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170,
    0x00DC, 0x00DD, 0x0162, 0x00DF, 0x0155, 0x00E1, 0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7,
    0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F, 0x0111, 0x0144, 0x0148, 0x00F3,
    0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD, 0x0163, 0x02D9,
];
const ISO8859_5: [u16; 96] = [
    0x00A0, 0x0401, 0x0402, 0x0403, 0x0404, 0x0405, 0x0406, 0x0407, 0x0408, 0x0409, 0x040A, 0x040B,
    0x040C, 0x00AD, 0x040E, 0x040F, 0x0410, 0x0411, 0x0412, 0x0413, 0x0414, 0x0415, 0x0416, 0x0417,
    0x0418, 0x0419, 0x041A, 0x041B, 0x041C, 0x041D, 0x041E, 0x041F, 0x0420, 0x0421, 0x0422, 0x0423,
    0x0424, 0x0425, 0x0426, 0x0427, 0x0428, 0x0429, 0x042A, 0x042B, 0x042C, 0x042D, 0x042E, 0x042F,
    0x0430, 0x0431, 0x0432, 0x0433, 0x0434, 0x0435, 0x0436, 0x0437, 0x0438, 0x0439, 0x043A, 0x043B,
    0x043C, 0x043D, 0x043E, 0x043F, 0x0440, 0x0441, 0x0442, 0x0443, 0x0444, 0x0445, 0x0446, 0x0447,
    0x0448, 0x0449, 0x044A, 0x044B, 0x044C, 0x044D, 0x044E, 0x044F, 0x2116, 0x0451, 0x0452, 0x0453,
    0x0454, 0x0455, 0x0456, 0x0457, 0x0458, 0x0459, 0x045A, 0x045B, 0x045C, 0x00A7, 0x045E, 0x045F,
];
const ISO8859_7: [u16; 96] = [
    0x00A0, 0x2018, 0x2019, 0x00A3, 0x20AC, 0x20AF, 0x00A6, 0x00A7, 0x00A8, 0x00A9, 0x037A, 0x00AB,
    0x00AC, 0x00AD, 0xFFFD, 0x2015, 0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x0384, 0x0385, 0x0386, 0x00B7,
    0x0388, 0x0389, 0x038A, 0x00BB, 0x038C, 0x00BD, 0x038E, 0x038F, 0x0390, 0x0391, 0x0392, 0x0393,
    0x0394, 0x0395, 0x0396, 0x0397, 0x0398, 0x0399, 0x039A, 0x039B, 0x039C, 0x039D, 0x039E, 0x039F,
    0x03A0, 0x03A1, 0xFFFD, 0x03A3, 0x03A4, 0x03A5, 0x03A6, 0x03A7, 0x03A8, 0x03A9, 0x03AA, 0x03AB,
    0x03AC, 0x03AD, 0x03AE, 0x03AF, 0x03B0, 0x03B1, 0x03B2, 0x03B3, 0x03B4, 0x03B5, 0x03B6, 0x03B7,
    0x03B8, 0x03B9, 0x03BA, 0x03BB, 0x03BC, 0x03BD, 0x03BE, 0x03BF, 0x03C0, 0x03C1, 0x03C2, 0x03C3,
    0x03C4, 0x03C5, 0x03C6, 0x03C7, 0x03C8, 0x03C9, 0x03CA, 0x03CB, 0x03CC, 0x03CD, 0x03CE, 0xFFFD,
];
const ISO8859_9: [u16; 96] = [
    0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x00A4, 0x00A5, 0x00A6, 0x00A7, 0x00A8, 0x00A9, 0x00AA, 0x00AB,
    0x00AC, 0x00AD, 0x00AE, 0x00AF, 0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x00B9, 0x00BA, 0x00BB, 0x00BC, 0x00BD, 0x00BE, 0x00BF, 0x00C0, 0x00C1, 0x00C2, 0x00C3,
    0x00C4, 0x00C5, 0x00C6, 0x00C7, 0x00C8, 0x00C9, 0x00CA, 0x00CB, 0x00CC, 0x00CD, 0x00CE, 0x00CF,
    0x011E, 0x00D1, 0x00D2, 0x00D3, 0x00D4, 0x00D5, 0x00D6, 0x00D7, 0x00D8, 0x00D9, 0x00DA, 0x00DB,
    0x00DC, 0x0130, 0x015E, 0x00DF, 0x00E0, 0x00E1, 0x00E2, 0x00E3, 0x00E4, 0x00E5, 0x00E6, 0x00E7,
    0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x00EC, 0x00ED, 0x00EE, 0x00EF, 0x011F, 0x00F1, 0x00F2, 0x00F3,
    0x00F4, 0x00F5, 0x00F6, 0x00F7, 0x00F8, 0x00F9, 0x00FA, 0x00FB, 0x00FC, 0x0131, 0x015F, 0x00FF,
];
const ISO8859_15: [u16; 96] = [
    0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x20AC, 0x00A5, 0x0160, 0x00A7, 0x0161, 0x00A9, 0x00AA, 0x00AB,
    0x00AC, 0x00AD, 0x00AE, 0x00AF, 0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x017D, 0x00B5, 0x00B6, 0x00B7,
    0x017E, 0x00B9, 0x00BA, 0x00BB, 0x0152, 0x0153, 0x0178, 0x00BF, 0x00C0, 0x00C1, 0x00C2, 0x00C3,
    0x00C4, 0x00C5, 0x00C6, 0x00C7, 0x00C8, 0x00C9, 0x00CA, 0x00CB, 0x00CC, 0x00CD, 0x00CE, 0x00CF,
    0x00D0, 0x00D1, 0x00D2, 0x00D3, 0x00D4, 0x00D5, 0x00D6, 0x00D7, 0x00D8, 0x00D9, 0x00DA, 0x00DB,
    0x00DC, 0x00DD, 0x00DE, 0x00DF, 0x00E0, 0x00E1, 0x00E2, 0x00E3, 0x00E4, 0x00E5, 0x00E6, 0x00E7,
    0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x00EC, 0x00ED, 0x00EE, 0x00EF, 0x00F0, 0x00F1, 0x00F2, 0x00F3,
    0x00F4, 0x00F5, 0x00F6, 0x00F7, 0x00F8, 0x00F9, 0x00FA, 0x00FB, 0x00FC, 0x00FD, 0x00FE, 0x00FF,
];

/// Transport streams for the tests and the demo: sections, packets and a made-up multiplex.
pub mod synth {
    use super::{crc32_mpeg, PACKET};
    use crate::epg::synth::{self as epg, Plan};
    use std::collections::{BTreeMap, VecDeque};

    /// A long section with its CRC-32: table `tid`, table extension `ext`, version 0, its one section numbered 0.
    pub fn section(tid: u8, ext: u16, body: &[u8]) -> Vec<u8> {
        section_n(tid, ext, 0, body)
    }

    /// The same, with a chosen section number (used as the last section number too).
    pub fn section_n(tid: u8, ext: u16, secnum: u8, body: &[u8]) -> Vec<u8> {
        let len = 5 + body.len() + 4;
        let mut s = vec![tid, 0xB0 | (len >> 8) as u8, len as u8, (ext >> 8) as u8, ext as u8, 0xC1, secnum, secnum];
        s.extend_from_slice(body);
        let crc = crc32_mpeg(&s);
        s.extend_from_slice(&crc.to_be_bytes());
        s
    }

    /// Packets of one PID carrying `secs` back to back, with the pointer field wherever a section starts.
    pub fn packetize(pid: u16, secs: &[Vec<u8>], cc: &mut u8) -> Vec<Vec<u8>> {
        let (mut data, mut starts) = (Vec::new(), Vec::new());
        for s in secs {
            starts.push(data.len());
            data.extend_from_slice(s);
        }
        let (mut out, mut pos) = (Vec::new(), 0);
        while pos < data.len() {
            let mut p = vec![0x47, (pid >> 8) as u8 & 0x1F, pid as u8, 0x10 | *cc];
            *cc = (*cc + 1) & 15;
            if let Some(s) = starts.iter().copied().find(|&s| s >= pos && s < pos + 183) {
                p[1] |= 0x40;
                p.push((s - pos) as u8);
            }
            let end = (pos + 188 - p.len()).min(data.len());
            p.extend_from_slice(&data[pos..end]);
            pos = end;
            p.resize(PACKET, 0xFF);
            out.push(p);
        }
        out
    }

    pub fn desc(tag: u8, c: &[u8]) -> Vec<u8> {
        [&[tag, c.len() as u8][..], c].concat()
    }

    /// An elementary stream of a PMT.
    pub fn es(st: u8, pid: u16, d: &[u8]) -> Vec<u8> {
        [&[st, 0xE0 | (pid >> 8) as u8, pid as u8, 0xF0 | (d.len() >> 8) as u8, d.len() as u8][..], d].concat()
    }

    /// The body of a PMT whose PCR travels on PID 0x100.
    pub fn pmt(d: &[u8], streams: &[Vec<u8>]) -> Vec<u8> {
        [&[0xE1, 0x00, 0xF0 | (d.len() >> 8) as u8, d.len() as u8][..], d, &streams.concat()].concat()
    }

    pub fn sdt_entry(id: u16, free_ca: bool, kind: u8, provider: &[u8], name: &[u8]) -> Vec<u8> {
        let sd = desc(0x48, &[&[kind, provider.len() as u8][..], provider, &[name.len() as u8], name].concat());
        let b3 = 0x80 | (free_ca as u8) << 4 | (sd.len() >> 8) as u8;
        [&[(id >> 8) as u8, id as u8, 0xFD, b3, sd.len() as u8][..], &sd].concat()
    }

    /// Text in DVB's character tables: as it is when ASCII, else as UTF-8 behind its selector.
    pub fn text(s: &str) -> Vec<u8> {
        if s.is_ascii() { s.as_bytes().to_vec() } else { [&[0x15][..], s.as_bytes()].concat() }
    }

    /// One service of a made-up multiplex: its streams as (stream type, PID), the first one carrying the PCR.
    #[derive(Clone, Debug)]
    pub struct Service {
        pub id: u16,
        pub name: String,
        pub provider: String,
        pub kind: u8,
        pub streams: Vec<(u8, u16)>,
        /// What it shows, for the guide.
        pub plan: Plan,
    }

    /// What a feed sends as its n-th unit; nothing where it is empty.
    pub type Maker = Box<dyn FnMut(u64) -> Vec<u8> + Send>;

    /// A stream of real access units in a made-up multiplex, looped: the demo's pictures, or its sound. Or of text.
    struct Feed {
        pid: u16,
        sound: bool,
        units: Vec<Vec<u8>>,
        text: Option<Maker>,
        fps: f64,
        /// How long before it is shown a unit goes out, but for a second, s.
        lead: f64,
        /// Units sent so far.
        sent: u64,
        queue: VecDeque<Vec<u8>>,
    }

    /// The time in seconds since 1970, and by how many minutes the clocks here are ahead of it.
    #[cfg(target_arch = "wasm32")]
    fn clock() -> (u64, i32) {
        let now = Date::new();
        ((now.time() / 1000.0) as u64, -now.behind_min() as i32)
    }

    #[cfg(target_arch = "wasm32")]
    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        type Date;
        #[wasm_bindgen(constructor)]
        fn new() -> Date;
        #[wasm_bindgen(method, js_name = getTime)]
        fn time(this: &Date) -> f64;
        #[wasm_bindgen(method, js_name = getTimezoneOffset)]
        fn behind_min(this: &Date) -> f64;
    }

    /// Outside of a browser it is always the same time.
    #[cfg(not(target_arch = "wasm32"))]
    fn clock() -> (u64, i32) {
        (1_797_942_896, 120)
    }

    /// How long before it is shown an access unit goes out, s.
    const LEAD_S: f64 = 0.5;

    /// A made-up multiplex as an endless transport stream: a round of PAT, PMTs, SDT, NIT, EIT and TDT every `every`
    /// packets, the services' streams in between.
    pub struct Mux {
        pub ts_id: u16,
        pub original_network_id: u16,
        pub network_id: u16,
        pub network_name: String,
        pub services: Vec<Service>,
        pub every: usize,
        /// Seconds since 1970 in the TDT when the stream began, and by how many minutes the clocks there are ahead of UTC.
        pub utc: u64,
        pub offset_min: i32,
        /// Sections of the guide for the days to come that are still to be sent, before it begins again.
        guide: VecDeque<Vec<u8>>,
        cc: BTreeMap<u16, u8>,
        count: usize,
        queue: VecDeque<Vec<u8>>,
        feeds: Vec<Feed>,
        /// Packets a second, which times the feeds.
        packets_per_s: f64,
        /// A stream to send instead of a made-up one, over and over, and the packet of it that is next.
        replay: Vec<u8>,
        replayed: usize,
        /// Streams of text: whose, on which PID, and the descriptor that says what they are.
        texts: Vec<(u16, u16, Vec<u8>)>,
    }

    impl Mux {
        pub fn new(ts_id: u16, network_id: u16, network_name: &str, services: Vec<Service>, every: usize, utc: u64) -> Mux {
            Mux {
                ts_id,
                original_network_id: network_id,
                network_id,
                network_name: network_name.into(),
                services,
                every: every.max(20),
                utc,
                offset_min: 120,
                guide: VecDeque::new(),
                cc: BTreeMap::new(),
                count: 0,
                queue: VecDeque::new(),
                feeds: Vec::new(),
                packets_per_s: 0.0,
                replay: Vec::new(),
                replayed: 0,
                texts: Vec::new(),
            }
        }

        /// Packets a second, once it has feeds.
        pub fn rate(&self) -> f64 {
            self.packets_per_s
        }

        /// A transport stream made elsewhere, sent over and over.
        pub fn replay(ts: Vec<u8>) -> Mux {
            Mux { replay: ts, ..Mux::new(0, 0, "", Vec::new(), 300, 0) }
        }

        /// Real video on `pid`: `units` (access units) looped at `fps`, each sent as it falls due in a stream of
        /// `packets_per_s`. Its PES packets carry no DTS, so the units must not be reordered (no B-pictures).
        pub fn feed(&mut self, pid: u16, units: Vec<Vec<u8>>, fps: f64, packets_per_s: f64) {
            self.packets_per_s = packets_per_s;
            if !units.is_empty() {
                self.feeds.push(Feed { pid, sound: false, units, text: None, fps, lead: LEAD_S, sent: 0, queue: VecDeque::new() });
            }
        }

        /// Real sound on `pid`: `frames` of AC-3, E-AC-3 or MPEG audio looped at `fps` frames a second, a PES packet each, timed
        /// on the same clock as the video, so that both loops begin together when they last as long.
        pub fn feed_sound(&mut self, pid: u16, frames: Vec<Vec<u8>>, fps: f64, packets_per_s: f64) {
            self.packets_per_s = packets_per_s;
            if !frames.is_empty() {
                self.feeds.push(Feed { pid, sound: true, units: frames, text: None, fps, lead: LEAD_S, sent: 0, queue: VecDeque::new() });
            }
        }

        /// Teletext or subtitles of a service, `fps` units a second. They come after the feeds before them and go out
        /// early: a picture of text is long, and must not hold up the programme's.
        pub fn feed_text(&mut self, service: u16, pid: u16, descriptor: Vec<u8>, fps: f64, packets_per_s: f64, text: Maker) {
            self.packets_per_s = packets_per_s;
            self.texts.push((service, pid, descriptor));
            self.feeds.push(Feed { pid, sound: true, units: Vec::new(), text: Some(text), fps, lead: 4.0 * LEAD_S, sent: 0, queue: VecDeque::new() });
        }

        /// The demo's multiplex for PLP `plp`: in PLP 0 three television services and a radio station, in any other
        /// one a television service and a radio station; every name made up.
        pub fn example(plp: u8) -> Mux {
            let tv = |id: u16, name: &str, plan: Plan, base: u16| Service {
                id,
                name: name.into(),
                provider: "Demo".into(),
                kind: 0x1F,
                streams: vec![(0x24, base + 1), (0x06, base + 2)],
                plan,
            };
            let radio = |id: u16, name: &str, pid: u16| Service {
                id,
                name: name.into(),
                provider: "Demo".into(),
                kind: 0x02,
                streams: vec![(0x06, pid)],
                plan: &[],
            };
            let (ts_id, services) = match plp {
                0 => (0x0F01, vec![
                    tv(0x0101, "Demo 1 HD", epg::GENERAL, 0x110),
                    tv(0x0102, "Demo 2 HD", epg::NATURE, 0x210),
                    tv(0x0103, "Demo Sport", epg::SPORT, 0x310),
                    radio(0x0104, "Demo Radio", 0x411),
                ]),
                _ => (0x0F02, vec![tv(0x0201, "Demo Mobile", epg::GENERAL, 0x510), radio(0x0202, "Demo Jazz", 0x611)]),
            };
            Mux::now(ts_id, "Demo T2", services)
        }

        /// The demo's DVB-T multiplex: two television services in H.264 and a radio station, every name made up.
        pub fn example_dvbt() -> Mux {
            let service = |id: u16, name: &str, plan: Plan, kind: u8, streams: Vec<(u8, u16)>| Service {
                id,
                name: name.into(),
                provider: "Demo".into(),
                kind,
                streams,
                plan,
            };
            let services = vec![
                service(0x0301, "Demo One", epg::GENERAL, 0x19, vec![(0x1B, 0x111), (0x03, 0x112)]),
                service(0x0302, "Demo Kids", epg::CHILDREN, 0x01, vec![(0x02, 0x211), (0x03, 0x212)]),
                service(0x0303, "Demo FM", &[], 0x02, vec![(0x03, 0x311)]),
            ];
            Mux::now(0x0E01, "Demo T", services)
        }

        /// A demo's multiplex, with the clock there is.
        fn now(ts_id: u16, network_name: &str, services: Vec<Service>) -> Mux {
            let (utc, offset_min) = clock();
            Mux { offset_min, ..Mux::new(ts_id, 0x3E80, network_name, services, 300, utc) }
        }

        fn pmt_pid(i: usize) -> u16 {
            0x100 * (i as u16 + 1)
        }

        fn tables(&mut self) {
            let mut pat = vec![0, 0, 0xE0, 0x10];
            for (i, s) in self.services.iter().enumerate() {
                let pid = Self::pmt_pid(i);
                pat.extend_from_slice(&[(s.id >> 8) as u8, s.id as u8, 0xE0 | (pid >> 8) as u8, pid as u8]);
            }
            let mut tables = vec![(0x00, section(0x00, self.ts_id, &pat))];
            for (i, s) in self.services.iter().enumerate() {
                // private data is told apart by its descriptor: here E-AC-3
                let mut streams: Vec<Vec<u8>> =
                    s.streams.iter().map(|&(st, pid)| es(st, pid, &if st == 0x06 { desc(0x7A, &[0]) } else { Vec::new() })).collect();
                streams.extend(self.texts.iter().filter(|t| t.0 == s.id).map(|(_, pid, d)| es(0x06, *pid, d)));
                let mut body = pmt(&[], &streams);
                let pcr = s.streams.first().map_or(0x1FFF, |v| v.1);
                (body[0], body[1]) = (0xE0 | (pcr >> 8) as u8, pcr as u8);
                tables.push((Self::pmt_pid(i), section(0x02, s.id, &body)));
            }
            let mut sdt = vec![(self.original_network_id >> 8) as u8, self.original_network_id as u8, 0xFF];
            for s in &self.services {
                sdt.extend(sdt_entry(s.id, false, s.kind, &text(&s.provider), &text(&s.name)));
            }
            tables.push((0x11, section(0x42, self.ts_id, &sdt)));
            let nd = desc(0x40, &text(&self.network_name));
            // the transport-stream loop carries each service's channel number (descriptor 0x83): here 1, 2, 3…
            let mut lcn = Vec::new();
            for (i, s) in self.services.iter().enumerate() {
                lcn.extend_from_slice(&[(s.id >> 8) as u8, s.id as u8, 0xFC, i as u8 + 1]);
            }
            let ld = desc(0x83, &lcn);
            let ts_entry = [
                &[(self.ts_id >> 8) as u8, self.ts_id as u8, (self.original_network_id >> 8) as u8, self.original_network_id as u8, 0xF0 | (ld.len() >> 8) as u8, ld.len() as u8][..],
                &ld,
            ]
            .concat();
            // and of the network's other multiplex, with the same service ids: 101, 102, 103…
            let mut other = ts_entry.clone();
            other[1] ^= 1;
            other[8..].chunks_exact_mut(4).for_each(|e| e[3] += 100);
            let ts_loop = [&[0xF0 | (2 * ts_entry.len() >> 8) as u8, 2 * ts_entry.len() as u8][..], &ts_entry, &other].concat();
            tables.push((0x10, section(0x40, self.network_id, &[&[0xF0, nd.len() as u8][..], &nd, &ts_loop].concat())));
            // the time goes on with the packets, where they have a rate
            let utc = self.utc + if self.packets_per_s > 0.0 { (self.count as f64 / self.packets_per_s) as u64 } else { 0 };
            let time = epg::time(utc);
            let ids = |s: &Service| (self.original_network_id, self.ts_id, s.id);
            for s in &self.services {
                // the present/following table: section 0 is what is on now, section 1 what is on next
                for (number, e) in epg::events(s.plan, self.offset_min, utc, utc + 86_400).into_iter().take(2).enumerate() {
                    tables.push((0x12, epg::section(0x4E, ids(s), number as u8, &[e])));
                }
            }
            if self.guide.is_empty() {
                self.guide = self.services.iter().flat_map(|s| epg::schedule(s.plan, self.offset_min, ids(s), utc)).collect();
            }
            // the days to come take a few seconds
            tables.extend(self.guide.drain(..self.guide.len().min(2)).map(|s| (0x12, s)));
            tables.push((0x14, [&[0x70, 0x70, 0x05][..], &time].concat()));
            // a TOT alongside the TDT: the same time and how far the clocks there are from it (descriptor 0x58)
            let (h, m) = (self.offset_min.unsigned_abs() / 60, self.offset_min.unsigned_abs() % 60);
            let bcd = |v: u32| ((v / 10) << 4 | v % 10) as u8;
            let off = desc(0x58, &[b'P', b'L', 0x00, (self.offset_min < 0) as u8, bcd(h), bcd(m), 0, 0, 0, 0, 0, 0, 0]);
            let mut tot = vec![0x73u8, 0, 0];
            tot.extend_from_slice(&time);
            tot.extend_from_slice(&[0xF0 | (off.len() >> 8) as u8, off.len() as u8]);
            tot.extend_from_slice(&off);
            let tl = tot.len() - 3 + 4;
            (tot[1], tot[2]) = (0x70 | (tl >> 8) as u8, tl as u8);
            let crc = crc32_mpeg(&tot);
            tot.extend_from_slice(&crc.to_be_bytes());
            tables.push((0x14, tot));
            for (pid, sec) in tables {
                let cc = self.cc.entry(pid).or_insert(0);
                self.queue.extend(packetize(pid, &[sec], cc));
            }
        }

        /// The next packet of the stream.
        pub fn packet(&mut self) -> Vec<u8> {
            if self.replay.len() >= PACKET {
                let at = self.replayed % (self.replay.len() / PACKET) * PACKET;
                self.replayed += 1;
                return self.replay[at..at + PACKET].to_vec();
            }
            if self.count % self.every == 0 && self.queue.is_empty() {
                self.tables();
            }
            self.count += 1;
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            let now = self.count as f64 / self.packets_per_s.max(1.0);
            for f in &mut self.feeds {
                if f.queue.is_empty() && f.sent as f64 / f.fps < now + f.lead {
                    // shown a second after the stream began, on the 33-bit clock of 90 kHz
                    let pts = ((f.sent as f64 * 90_000.0 / f.fps).round() as u64 + 90_000) & ((1 << 33) - 1);
                    let made = f.text.as_mut().map(|t| t(f.sent));
                    let unit = made.as_ref().unwrap_or_else(|| &f.units[(f.sent % f.units.len() as u64) as usize]);
                    f.sent += 1;
                    if unit.is_empty() {
                        continue;
                    }
                    let cc = self.cc.entry(f.pid).or_insert(0);
                    let pes = (if f.sound { crate::tv::synth::audio_pes } else { crate::tv::synth::pes })(pts, unit);
                    let ts = crate::tv::synth::packetize(f.pid, &pes, cc);
                    f.queue.extend(ts.chunks(PACKET).map(<[u8]>::to_vec));
                }
            }
            if let Some(p) = self.feeds.iter_mut().find_map(|f| f.queue.pop_front()) {
                return p;
            }
            // the other streams take turns; their contents do not matter here
            let fed: Vec<u16> = self.feeds.iter().map(|f| f.pid).collect();
            let pids: Vec<u16> =
                self.services.iter().flat_map(|s| s.streams.iter().map(|v| v.1)).filter(|p| !fed.contains(p)).collect();
            let pid = pids.get(self.count % pids.len().max(1)).copied().unwrap_or(0x1FFF);
            let cc = self.cc.entry(pid).or_insert(0);
            let mut p = vec![0x47, (pid >> 8) as u8 & 0x1F, pid as u8, 0x10 | *cc];
            *cc = (*cc + 1) & 15;
            p.extend((0..PACKET - 4).map(|i| (i as u8).wrapping_mul(37) ^ self.count as u8));
            p
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;


    /// A made-up multiplex: two services, one of them a radio station behind conditional access.
    fn multiplex() -> Vec<Vec<u8>> {
        let pat = section(0x00, 0x2A31, &[0, 0, 0xE0, 0x10, 0x01, 0x01, 0xE1, 0x00, 0x01, 0x02, 0xE2, 0x00]);
        let pmt1 = section(0x02, 0x0101, &pmt(&[], &[
            es(0x24, 0x111, &[]),
            es(0x11, 0x112, &desc(0x0A, b"pol\0")),
            es(0x06, 0x113, &desc(0x7A, &[0])),
            es(0x06, 0x114, &desc(0x56, &[b'p', b'o', b'l', 0x09, 0x00])),
            es(0x05, 0x115, &[]),
        ]));
        let pmt2 = section(0x02, 0x0102, &pmt(&desc(0x09, &[0x0B, 0x00, 0xE3, 0x00]), &[es(0x03, 0x211, &[])]));
        let mut name1 = vec![0x10, 0x00, 0x02];
        name1.extend_from_slice(b"Przyk\xb3ad HD");
        let sdt_body = [
            &[0x7F, 0xF0, 0xFF][..],
            &sdt_entry(0x0101, false, 0x1F, b"Example", &name1),
            &sdt_entry(0x0102, true, 0x02, b"", b"Radio Testowe"),
        ]
        .concat();
        let sdt = section(0x42, 0x2A31, &sdt_body);
        let nd = desc(0x40, b"Example Network");
        let nit = section(0x40, 0x3E80, &[&[0xF0, nd.len() as u8][..], &nd, &[0xF0, 0x00]].concat());
        let mut title = vec![0x10, 0x00, 0x02];
        title.extend_from_slice(b"Wiadomo\xb6ci");
        let se = desc(0x4D, &[&b"pol"[..], &[title.len() as u8], &title, &[0]].concat());
        let ev = [&[0x00, 0x01, 0xEF, 0xD4, 0x12, 0x00, 0x00, 0x00, 0x30, 0x00, 0x80 | (se.len() >> 8) as u8][..], &[se.len() as u8], &se].concat();
        let eit = section(0x4E, 0x0101, &[&[0x2A, 0x31, 0x7F, 0xF0, 0x01, 0x4E][..], &ev].concat());
        let tdt = vec![0x70, 0x70, 0x05, 0xEF, 0xD4, 0x12, 0x34, 0x56];
        let mut cc = [0u8; 8];
        let mut out = Vec::new();
        for (i, (pid, secs)) in [
            (0x00u16, vec![pat]),
            (0x100, vec![pmt1]),
            (0x200, vec![pmt2]),
            (0x11, vec![sdt]),
            (0x10, vec![nit]),
            (0x12, vec![eit]),
            (0x14, vec![tdt]),
        ]
        .into_iter()
        .enumerate()
        {
            out.extend(packetize(pid, &secs, &mut cc[i]));
        }
        out
    }

    #[test]
    fn a_programme_has_streams_only_once_its_pmt_came() {
        let mut d = Demux::new();
        let mut found = Vec::new();
        for p in multiplex() {
            d.push(&p);
            found.push(d.streams_of(0x0101).map(|(s, _)| s.len()));
        }
        // the PAT comes first and names the programme, and says nothing of what is in it
        assert_eq!(found[0], None);
        assert_eq!(d.streams_of(0x0101), Some((vec![("HEVC", 0x111), ("AAC", 0x112), ("E-AC-3", 0x113), ("teletext", 0x114)], false)));
        assert!(found.iter().flatten().all(|&n| n > 0));
    }

    #[test]
    fn the_made_up_multiplex_comes_back_whole() {
        let mut mux = Mux::example(0);
        let mut d = Demux::new();
        for _ in 0..700 {
            d.push(&mux.packet());
        }
        assert!(d.complete());
        let s = d.summary();
        assert_eq!(s.errors, 0);
        assert_eq!(s.network_name.as_deref(), Some("Demo T2"));
        assert_eq!(s.services.len(), 4);
        assert_eq!(s.services[0].name.as_deref(), Some("Demo 1 HD"));
        assert_eq!(s.services[0].streams, ["HEVC", "E-AC-3"]);
        assert_eq!(s.services[3].streams, ["E-AC-3"]);
        // 12:34 in UTC is 14:34 there
        assert_eq!(s.services[0].now.as_deref(), Some("The Old Harbour"));
        assert_eq!(s.services[0].next.as_deref(), Some("Quiz of the Day"));
        assert_eq!(s.services[3].now, None);
        assert_eq!((s.services[0].lcn, s.services[3].lcn), (Some(1), Some(4)));
        assert_eq!(s.utc, Some(mux.utc));
        assert_eq!(s.local_offset_min, Some(120));
    }

    #[test]
    fn names_the_services_and_their_streams() {
        let mut d = Demux::new();
        for p in multiplex() {
            d.push(&p);
        }
        let s = d.summary();
        assert_eq!((s.ts_id, s.original_network_id, s.network_id), (Some(0x2A31), Some(0x7FF0), Some(0x3E80)));
        assert_eq!(s.network_name.as_deref(), Some("Example Network"));
        assert_eq!(s.utc, Some(1_797_942_896));
        assert_eq!(s.errors, 0);
        assert_eq!(s.services.len(), 2);
        let (a, b) = (&s.services[0], &s.services[1]);
        assert_eq!(a.name.as_deref(), Some("Przykład HD"));
        assert_eq!(a.provider.as_deref(), Some("Example"));
        assert_eq!(a.kind, Some(0x1F));
        assert_eq!(a.streams, ["HEVC", "AAC", "E-AC-3", "teletext"]);
        assert_eq!(a.now.as_deref(), Some("Wiadomości"));
        assert!(!a.scrambled);
        assert_eq!((b.name.as_deref(), b.provider.as_deref(), b.kind), (Some("Radio Testowe"), None, Some(0x02)));
        assert_eq!(b.streams, ["MPEG audio"]);
        assert!(b.scrambled);
    }

    #[test]
    fn a_programme_is_scrambled_when_its_packets_are_whatever_the_tables_announce() {
        let mut d = Demux::new();
        for p in multiplex() {
            d.push(&p);
        }
        let services = |d: &Demux| d.summary().services.iter().map(|s| (s.id, s.scrambled)).collect::<Vec<_>>();
        let [(tv, false), (radio, true)] = services(&d)[..] else { panic!("{:?}", services(&d)) };
        let mut packet = |service: u16, stream: usize, control: u8| {
            let pid = d.streams_of(service).unwrap().0[stream].1;
            let mut p = [0u8; PACKET];
            p[..4].copy_from_slice(&[0x47, (pid >> 8) as u8, pid as u8, control]);
            d.push(&p);
            (d.streams_of(service).unwrap().1, services(&d))
        };
        // the radio's sound goes in the clear, though its table says it is scrambled
        assert_eq!(packet(radio, 0, 0x10), (false, vec![(tv, false), (radio, false)]));
        // television goes by its picture, not its sound, and a packet without a payload says nothing
        assert!(!packet(tv, 0, 0x10).0);
        assert!(!packet(tv, 1, 0x90).0);
        assert!(!packet(tv, 0, 0xA0).0);
        assert_eq!(packet(tv, 0, 0x90), (true, vec![(tv, true), (radio, false)]));
        assert!(!packet(tv, 0, 0x11).0);
    }

    #[test]
    fn sections_spanning_packets_and_sharing_them_come_back() {
        let mut long = Vec::new();
        for i in 0..12u16 {
            long.extend(sdt_entry(0x0200 + i, false, 0x01, b"Example", format!("Service number {i}").as_bytes()));
        }
        let pat = section(0x00, 7, &[0x02, 0x00, 0xE3, 0x00]);
        let pmt1 = section(0x02, 0x0200, &pmt(&[], &[es(0x1B, 0x301, &[])]));
        let sdt = section(0x42, 7, &[&[0x00, 0x01, 0xFF][..], &long].concat());
        assert!(sdt.len() > 2 * 184);
        let mut cc = [0u8; 3];
        let mut d = Demux::new();
        // two sections in a row on one PID: the second starts inside a packet, behind the pointer field
        let other = section(0x46, 9, &[0; 20]);
        for p in packetize(0x00, &[pat], &mut cc[0])
            .into_iter()
            .chain(packetize(0x300, &[pmt1], &mut cc[1]))
            .chain(packetize(0x11, &[other, sdt], &mut cc[2]))
        {
            d.push(&p);
        }
        let s = d.summary();
        assert_eq!(s.services.len(), 12);
        assert_eq!(s.services[11].name.as_deref(), Some("Service number 11"));
        assert_eq!(s.services[0].streams, ["H.264"]);
    }

    #[test]
    fn broken_sections_are_dropped() {
        let mut d = Demux::new();
        let mut ps = multiplex();
        // a bit error in the SDT, and the NIT's first packet flagged as broken by the demodulator
        let sdt = ps.iter().position(|p| p[2] == 0x11).unwrap();
        ps[sdt][40] ^= 4;
        let nit = ps.iter().position(|p| p[2] == 0x10).unwrap();
        ps[nit][1] |= 0x80;
        for p in &ps {
            d.push(p);
        }
        let s = d.summary();
        assert!(s.services.iter().all(|v| v.name.is_none()));
        assert_eq!(s.network_name, None);
        assert_eq!(s.errors, 1);
        assert_eq!(s.services[0].streams.len(), 4);
        // a skipped continuity counter in the middle of a section loses that section
        let mut long = Vec::new();
        for i in 0..20u16 {
            long.extend(sdt_entry(i + 1, false, 0x01, b"", format!("Name {i}").as_bytes()));
        }
        let sdt = section(0x42, 0x2A31, &[&[0x00, 0x01, 0xFF][..], &long].concat());
        let mut ps = packetize(0x11, &[sdt], &mut 0);
        assert!(ps.len() >= 2);
        ps.remove(1);
        let mut d = Demux::new();
        for p in &ps {
            d.push(p);
        }
        assert!(d.summary().services.is_empty());
    }

    #[test]
    fn text_follows_the_character_tables() {
        assert_eq!(dvb_text(b"Caf\xC2e"), "Cafe\u{301}");
        assert_eq!(dvb_text(b"\xE8\xC2od\xC2z"), "Ło\u{301}dz\u{301}");
        assert_eq!(dvb_text(b"\x01\xBC\xD8\xE0"), "Мир");
        assert_eq!(dvb_text(b"\x15Gr\xC3\xBC\xC3\x9Fe"), "Grüße");
        assert_eq!(dvb_text(b"\x11\x00A\x04\x16"), "AЖ");
        assert_eq!(dvb_text(b"\x86Two\x87\x8Alines "), "Two lines");
        assert_eq!(dvb_text(b"\x10\x00\x01Fran\xE7ais"), "Français");
    }

    #[test]
    fn chinese_text_is_told_from_an_accent() {
        let (dtmb, other) = (Demux::of_dtmb(), Demux::new());
        assert_eq!(dtmb.text(b"\xD0\xC2\xCE\xC5 1").as_deref(), Some("<D0C2><CEC5> 1"));
        assert_eq!(dtmb.text(b"\xD0\xC2\xB2\x74\xCE\xC5").as_deref(), Some("<D0C2><B274><CEC5>"));
        assert_eq!(dtmb.text(b"Se\xC2nal").as_deref(), Some("Sen\u{301}al"));
        assert_eq!(dtmb.text(b"\x15\xE6\x96\xB0").as_deref(), Some("新"));
        assert_eq!(dtmb.text(b"News").as_deref(), Some("News"));
        assert_eq!(other.text(b"\xE8\xC2od\xC2z").as_deref(), Some("Ło\u{301}dz\u{301}"));
        assert_eq!(other.text(b"\x13\xD0\xC2").as_deref(), Some("<D0C2>"));
    }
}
