//! RDS from the FM MPX signal. The 57 kHz carrier comes from the tripled phase
//! of the 19 kHz pilot, the bit clock too (a bit is 16 pilot periods), then biphase, differential decoding,
//! 26-bit blocks with CRC and offset words, groups 0A/0B (name, AF), 2A/2B (RadioText), 4A (clock), RadioText+ (the
//! artist and title its tags mark in the RadioText, announced in 3A), 8A (traffic messages, tmc.rs) and 14A (EON: the
//! names of the broadcaster's other programmes).
//!
//! This works at any MPX sample rate (filters scale with it) and does not name PTY codes:
//! RDS (Europe) and RBDS (North America) use different tables, so naming belongs to the UI and its region.

use std::collections::{HashMap, VecDeque};

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{convolve_same, lowpass, taps_for};
use crate::tmc::{self, Traffic};

const REF_FS: f64 = 228e3; // tap counts below are for 228 kHz and scaled from there
/// The open data application RadioText+ (RDS Forum R06/040), and the content types read from its tags.
pub const RTPLUS_AID: u16 = 0x4BD7;
/// The AID a station puts in a 3A group to say its 8A groups carry the TMC traffic service (Alert-C).
pub const TMC_AID: u16 = 0xCD46;
/// The programme type of an alarm, in RDS and in North America's RBDS alike.
const ALARM: u8 = 31;
const TITLE: u8 = 1;
const ARTIST: u8 = 4;
const BAND: u8 = 9;
const PILOT_HZ: f64 = 19e3;
/// A pilot this far over the noise beside it, dB, is a station's; noise alone gets to about 1. RDS takes its carrier and
/// its bit clock from the pilot, so without one there is nothing to read, and yet the bits of noise pass for a group
/// (blocks A and B in a row) in two captures of a thousand. The strongest RDS allowed beside the weakest pilot starts to
/// be read right here.
pub const MIN_PILOT_DB: f64 = 10.0;

/// EBU character set (G0) for codes 0x80–0xFF.
const G0: &str = "áàéèíìóòúùÑÇŞβ¡Ĳâäêëîïôöûüñçşğıĳªα©‰Ǧěňőπ€£$←↑→↓º¹²³±İńűµ¿÷°¼½¾§\
                  ÁÀÉÈÍÌÓÒÚÙŘČŠŽĐĿÂÄÊËÎÏÔÖÛÜřčšžđŀÃÅÆŒŷÝÕØÞŊŔĆŚŹŦðãåæœŵýõøþŋŕćśźŧ ";

fn char_of(c: u16) -> char {
    match c {
        0x20..=0x7E => c as u8 as char,
        0x80..=0xFF => G0.chars().nth((c - 0x80) as usize).unwrap_or('·'),
        _ => '·',
    }
}

pub fn crc10(info: u16) -> u16 {
    let mut reg = (info as u32) << 10;
    for i in (10..=25).rev() {
        if reg >> i & 1 == 1 {
            reg ^= 0x5B9 << (i - 10);
        }
    }
    (reg & 0x3FF) as u16
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum Offset {
    A,
    B,
    C,
    Cp,
    D,
}

pub const OFFSET_WORDS: [(u16, Offset); 5] =
    [(0x0FC, Offset::A), (0x198, Offset::B), (0x168, Offset::C), (0x350, Offset::Cp), (0x1B4, Offset::D)];

/// A group: blocks A..D, C and D missing when their CRC failed.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Group {
    pub a: u16,
    pub b: u16,
    pub c: Option<u16>,
    pub d: Option<u16>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Clock {
    /// UTC, milliseconds since 1970.
    pub utc_ms: f64,
    /// Local time offset from UTC, minutes.
    pub offset_min: i32,
}

/// What one MPX buffer yielded.
#[derive(Clone, Debug, Serialize, Default)]
pub struct Decoded {
    pub pilot_hz: f64,
    /// Pilot power over the noise next to it, dB: more than `MIN_PILOT_DB` means a stereo broadcast FM station, and
    /// only then are there bits, blocks and groups.
    pub pilot_snr_db: f64,
    pub bits: usize,
    pub blocks: usize,
    pub groups: Vec<Group>,
}

/// Recovers RDS groups from MPX samples at `fs`.
pub fn decode_mpx(m: &[f32], fs: f64) -> Decoded {
    let n = m.len();
    if n < (fs * 0.2) as usize {
        return Decoded::default();
    }
    let mc: Vec<Complex32> = m.iter().map(|&v| Complex32::new(v, 0.0)).collect();

    // pilot: shift 19 kHz to zero and keep ±150 Hz
    let w0 = 2.0 * std::f64::consts::PI * PILOT_HZ / fs;
    let shifted: Vec<Complex32> = mc
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let (s, c) = (w0 * i as f64).sin_cos();
            v * Complex32::new(c as f32, -s as f32)
        })
        .collect();
    let narrow = lowpass(taps_for(2001, REF_FS, fs), 150.0, fs);
    let pilot = convolve_same(&shifted, &narrow);
    let pilot_power: f64 = pilot.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / n as f64;

    // noise next to the pilot (17.5 kHz, same filter) for the pilot SNR
    let w1 = 2.0 * std::f64::consts::PI * 17.5e3 / fs;
    let beside: Vec<Complex32> = mc
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let (s, c) = (w1 * i as f64).sin_cos();
            v * Complex32::new(c as f32, -s as f32)
        })
        .collect();
    let noise_power: f64 =
        convolve_same(&beside, &narrow).iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / n as f64;
    let pilot_snr_db = 10.0 * ((pilot_power + 1e-30) / (noise_power + 1e-30)).log10();

    // absolute pilot phase (f64: it grows to ~2π·19000·t)
    let mut phase = vec![0f64; n];
    let mut prev = 0f64;
    let mut unwrapped = 0f64;
    for (i, p) in pilot.iter().enumerate() {
        let a = p.arg() as f64;
        let mut d = a - prev;
        if d > std::f64::consts::PI {
            d -= 2.0 * std::f64::consts::PI;
        } else if d < -std::f64::consts::PI {
            d += 2.0 * std::f64::consts::PI;
        }
        unwrapped += if i == 0 { a } else { d };
        prev = a;
        phase[i] = unwrapped + w0 * i as f64;
    }
    let pilot_hz = slope(&phase, fs) / (2.0 * std::f64::consts::PI);
    if pilot_snr_db <= MIN_PILOT_DB {
        return Decoded { pilot_hz, pilot_snr_db, ..Default::default() };
    }

    // RDS: 57 kHz (3 × pilot phase) to zero, ±2.4 kHz, BPSK rotated onto the real axis
    let base: Vec<Complex32> = m
        .iter()
        .zip(&phase)
        .map(|(&v, &ph)| {
            let (s, c) = (3.0 * ph).sin_cos();
            Complex32::new(v * c as f32, -v * s as f32)
        })
        .collect();
    let mut b = convolve_same(&base, &lowpass(taps_for(801, REF_FS, fs), 2400.0, fs));
    let sq: Complex32 = b.iter().map(|v| v * v).sum();
    let rot = Complex32::from_polar(1.0, -sq.arg() / 2.0);
    for v in &mut b {
        *v *= rot;
    }

    // bit timing from the pilot phase: try 32 offsets, keep the one with the most decisive soft bits
    let u: Vec<f64> = phase.iter().map(|ph| ph / (2.0 * std::f64::consts::PI * 16.0)).collect();
    let mut best: Option<(f64, Vec<f64>)> = None;
    for step in 0..32 {
        let o = step as f64 / 32.0;
        // without a pilot the phase may wander backwards, so size the bins from the real extremes
        let (lo, hi) = u.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &v| (a.min(v), b.max(v)));
        let k0 = (lo - o).floor() as i64;
        let len = ((hi - o).floor() as i64 - k0 + 1) as usize;
        let mut soft = vec![0f64; len];
        for (uv, bv) in u.iter().zip(&b) {
            let f = uv - o;
            let k = f.floor();
            let pol = if f - k < 0.5 { 1.0 } else { -1.0 };
            soft[(k as i64 - k0) as usize] += bv.re as f64 * pol;
        }
        if soft.len() < 3 {
            continue;
        }
        let soft = soft[1..soft.len() - 1].to_vec();
        let e: f64 = soft.iter().map(|v| v.abs()).sum();
        if best.as_ref().is_none_or(|(be, _)| e > *be) {
            best = Some((e, soft));
        }
    }
    let Some((_, soft)) = best else { return Decoded { pilot_hz, pilot_snr_db, ..Default::default() } };
    let hard: Vec<u8> = soft.iter().map(|&v| (v > 0.0) as u8).collect();
    let bits: Vec<u8> = hard.windows(2).map(|w| w[0] ^ w[1]).collect();

    let blocks = find_blocks(&bits);
    let groups = assemble(&blocks);
    Decoded { pilot_hz, pilot_snr_db, bits: bits.len(), blocks: blocks.len(), groups }
}

/// Least-squares slope of y over time.
fn slope(y: &[f64], fs: f64) -> f64 {
    let n = y.len() as f64;
    let mt = (n - 1.0) / 2.0 / fs;
    let my = y.iter().sum::<f64>() / n;
    let (mut num, mut den) = (0.0, 0.0);
    for (i, v) in y.iter().enumerate() {
        let t = i as f64 / fs - mt;
        num += t * (v - my);
        den += t * t;
    }
    num / den
}

/// Every position where 26 bits carry a valid CRC with a known offset word: (position, offset, info).
pub fn find_blocks(bits: &[u8]) -> Vec<(usize, Offset, u16)> {
    let mut w: u32 = 0;
    let mut out = Vec::new();
    for (i, &bt) in bits.iter().enumerate() {
        w = ((w << 1) | bt as u32) & ((1 << 26) - 1);
        if i >= 25 {
            let info = (w >> 10) as u16;
            let chk = (w & 0x3FF) as u16;
            let syndrome = chk ^ crc10(info);
            if let Some((_, o)) = OFFSET_WORDS.iter().find(|(word, _)| *word == syndrome) {
                out.push((i - 25, *o, info));
            }
        }
    }
    out
}

fn assemble(blocks: &[(usize, Offset, u16)]) -> Vec<Group> {
    let at: HashMap<(usize, u8), u16> = blocks.iter().map(|&(p, o, v)| ((p, o as u8), v)).collect();
    let get = |p: usize, o: Offset| at.get(&(p, o as u8)).copied();
    blocks
        .iter()
        .filter(|(_, o, _)| *o == Offset::A)
        .filter_map(|&(p, _, a)| {
            let b = get(p + 26, Offset::B)?;
            let c = get(p + 52, Offset::C).or(get(p + 52, Offset::Cp));
            Some(Group { a, b, c, d: get(p + 78, Offset::D) })
        })
        .collect()
}

/// Station details gathered from groups, possibly over many captures. Missing characters stay '\0' until heard.
#[derive(Clone, Debug, Serialize)]
pub struct Station {
    pub pi: u16,
    pub ps: String,
    pub rt: String,
    pub pty: Option<u8>,
    /// The programme type of its latest groups is the alarm: it warns the public right now.
    pub alarm: bool,
    pub tp: bool,
    pub ta: bool,
    /// Extended country code (RDS, group 1A), with the PI's country nibble it names the country; None when not sent.
    pub ecc: Option<u8>,
    /// Programme type name (group 10A), the station's own words for its format; None when not sent.
    pub pty_name: Option<String>,
    /// The station carries the TMC traffic service (group 8A, announced in 3A with AID 0xCD46).
    pub tmc: bool,
    /// How many 8A traffic groups came by.
    pub tmc_messages: u32,
    /// What they tell of, by kind; where, only a licensed table of places knows.
    pub traffic: Vec<Traffic>,
    pub af_mhz: Vec<f32>,
    pub clock: Option<Clock>,
    pub groups: u32,
    pub group_types: Vec<(String, u32)>,
    /// Name complete (all four segments heard).
    pub ps_complete: bool,
    /// RadioText complete, to its end. Until then `rt` has gaps.
    pub rt_complete: bool,
    /// What RadioText+ marks in the RadioText, while the station says an item is running and once the marked
    /// characters came whole.
    pub artist: Option<String>,
    pub title: Option<String>,
    /// The broadcaster's other programmes (EON), those whose name came whole.
    pub others: Vec<Other>,
}

/// Another programme of the same broadcaster: its PI and name.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Other {
    pub pi: u16,
    pub ps: String,
}

#[derive(Default)]
pub struct Accumulator {
    pi_votes: HashMap<u16, u32>,
    ps: [char; 8],
    ps_seen: u8,
    /// The RadioText, with '\r' where it ends; how many times each of its 16 parts came, and how long one is.
    rt: Vec<char>,
    rt_times: [u8; 16],
    rt_part: usize,
    rt_ab: Option<bool>,
    pty: HashMap<u8, u32>,
    /// Of the latest groups.
    ptys: VecDeque<u8>,
    tp: (u32, u32),
    ta: (u32, u32),
    ecc: HashMap<u8, u32>,
    ptyn: [char; 8],
    ptyn_seen: u8,
    tmc: bool,
    tmc_messages: u32,
    traffic: tmc::Reader,
    af: std::collections::BTreeSet<u16>,
    clock: Option<Clock>,
    types: HashMap<String, u32>,
    groups: u32,
    /// The group that carries RT+, from its 3A announcement.
    rtplus: Option<(u16, u16)>,
    /// RT+ tags by content type: where in the RadioText, how long. The item toggle and running bits of the latest.
    tags: HashMap<u8, (usize, usize)>,
    item: Option<bool>,
    running: bool,
    /// Other programmes' names by PI, with the segments heard.
    eon: std::collections::BTreeMap<u16, ([char; 8], u8)>,
}

impl Accumulator {
    pub fn new() -> Self {
        Self { ps: ['\0'; 8], rt: vec!['\0'; 64], ..Default::default() }
    }

    pub fn add(&mut self, groups: &[Group]) {
        for g in groups {
            *self.pi_votes.entry(g.a).or_default() += 1;
        }
        let Some(pi) = self.pi() else { return };
        let mut traffic = Vec::new();
        for g in groups.iter().filter(|g| g.a == pi) {
            self.groups += 1;
            let (t, ver) = (g.b >> 12 & 0xF, g.b >> 11 & 1);
            *self.types.entry(format!("{t}{}", if ver == 0 { 'A' } else { 'B' })).or_default() += 1;
            let pty = (g.b >> 5 & 0x1F) as u8;
            *self.pty.entry(pty).or_default() += 1;
            self.ptys.push_back(pty);
            if self.ptys.len() > 5 {
                self.ptys.pop_front();
            }
            if g.b >> 10 & 1 == 1 {
                self.tp.0 += 1
            } else {
                self.tp.1 += 1
            }
            if self.rtplus == Some((t, ver)) {
                if let (Some(c), Some(d)) = (g.c, g.d) {
                    self.rtplus_tags(g.b, c, d);
                }
                continue;
            }
            match (t, ver) {
                (0, _) => {
                    if let Some(d) = g.d {
                        let seg = (g.b & 3) as usize;
                        self.ps[2 * seg] = char_of(d >> 8);
                        self.ps[2 * seg + 1] = char_of(d & 0xFF);
                        self.ps_seen |= 1 << seg;
                    }
                    if g.b >> 4 & 1 == 1 {
                        self.ta.0 += 1
                    } else {
                        self.ta.1 += 1
                    }
                    if ver == 0
                        && let Some(c) = g.c
                    {
                        for code in [c >> 8, c & 0xFF] {
                            if (1..=204).contains(&code) {
                                self.af.insert(code);
                            }
                        }
                    }
                }
                (2, _) => {
                    // the A/B flag flips when the station starts a new text
                    let ab = g.b >> 4 & 1 == 1;
                    if self.rt_ab.is_some_and(|x| x != ab) {
                        self.new_text();
                    }
                    self.rt_ab = Some(ab);
                    let seg = (g.b & 0xF) as usize;
                    let chars: Vec<u16> = match (ver, g.c, g.d) {
                        (0, Some(c), Some(d)) => vec![c >> 8, c & 0xFF, d >> 8, d & 0xFF],
                        (1, _, Some(d)) => vec![d >> 8, d & 0xFF],
                        _ => continue,
                    };
                    let at = seg * chars.len();
                    // what comes after the end is filling
                    if self.rt_end().is_some_and(|end| at > end) {
                        continue;
                    }
                    let mut part: Vec<char> = chars.iter().map(|&ch| if ch == 0x0D { '\r' } else { char_of(ch) }).collect();
                    if let Some(end) = part.iter().position(|&c| c == '\r') {
                        part[end + 1..].fill(' ');
                    }
                    // some stations change the text and leave the flag
                    if self.rt_times[seg] > 0 && self.rt[at..at + part.len()] != part[..] {
                        self.new_text();
                    }
                    self.rt[at..at + part.len()].copy_from_slice(&part);
                    self.rt_times[seg] = self.rt_times[seg].saturating_add(1);
                    self.rt_part = part.len();
                }
                (4, 0) => {
                    if let (Some(c), Some(d)) = (g.c, g.d) {
                        self.clock = Some(clock(g.b, c, d));
                    }
                }
                (3, 0) => {
                    // an open data application: B's last five bits name the group that carries it, D is its AID
                    let (at, at_ver) = (g.b >> 1 & 0xF, g.b & 1);
                    if g.d == Some(RTPLUS_AID) && !matches!(at, 0 | 2 | 3 | 4 | 14 | 15) {
                        self.rtplus = Some((at, at_ver));
                    }
                    if g.d == Some(TMC_AID) {
                        self.tmc = true;
                    }
                }
                (1, 0) => {
                    // slow labelling: block C, variant 0 (its top three bits) carries the extended country code
                    if let Some(c) = g.c
                        && c >> 12 & 7 == 0
                        && c & 0xFF != 0
                    {
                        *self.ecc.entry((c & 0xFF) as u8).or_default() += 1;
                    }
                }
                (8, 0) => {
                    self.tmc = true;
                    self.tmc_messages += 1;
                    if let (Some(c), Some(d)) = (g.c, g.d) {
                        traffic.push((g.b, c, d));
                    }
                }
                (10, 0) => {
                    // programme type name: eight characters in two segments, like the station name
                    if let (Some(c), Some(d)) = (g.c, g.d) {
                        let seg = (g.b & 1) as usize;
                        for (j, ch) in [c >> 8, c & 0xFF, d >> 8, d & 0xFF].into_iter().enumerate() {
                            self.ptyn[seg * 4 + j] = char_of(ch);
                        }
                        self.ptyn_seen |= 1 << seg;
                    }
                }
                (14, 0) => {
                    // EON: variants 0-3 carry the other programme's name two characters at a time, D its PI
                    if let (Some(c), Some(d)) = (g.c, g.d) {
                        let seg = (g.b & 0xF) as usize;
                        if seg < 4 && d != pi {
                            let (ps, seen) = self.eon.entry(d).or_insert((['\0'; 8], 0));
                            ps[2 * seg] = char_of(c >> 8);
                            ps[2 * seg + 1] = char_of(c & 0xFF);
                            *seen |= 1 << seg;
                        }
                    }
                }
                _ => {}
            }
        }
        self.traffic.add(&traffic);
    }

    /// An RT+ group: two tags, each a content type, a start and a length less one (the second's in five bits).
    fn rtplus_tags(&mut self, b: u16, c: u16, d: u16) {
        let toggle = b >> 4 & 1 == 1;
        // a new item: what the tags said about the one before no longer holds
        if self.item.is_some_and(|x| x != toggle) {
            self.tags.clear();
        }
        self.item = Some(toggle);
        self.running = b >> 3 & 1 == 1;
        let first = (((b & 7) << 3 | c >> 13) as u8, (c >> 7 & 0x3F) as usize, (c >> 1 & 0x3F) as usize + 1);
        let second = (((c & 1) << 5 | d >> 11) as u8, (d >> 5 & 0x3F) as usize, (d & 0x1F) as usize + 1);
        for (ct, start, len) in [first, second] {
            // content type 0 is a placeholder
            if ct != 0 && start + len <= 64 {
                self.tags.insert(ct, (start, len));
            }
        }
    }

    pub fn pi(&self) -> Option<u16> {
        self.pi_votes.iter().max_by_key(|(_, n)| **n).map(|(pi, _)| *pi)
    }

    fn new_text(&mut self) {
        self.rt = vec!['\0'; 64];
        self.rt_times = [0; 16];
        self.tags.clear();
    }

    fn rt_end(&self) -> Option<usize> {
        self.rt.iter().position(|&c| c == '\r')
    }

    /// Whether every part of the RadioText came, up to its end. A station whose text is short should mark the end, and
    /// one that doesn't just starts over: its text is whole when the first part came `NO_MORE` times and none came past
    /// the last.
    fn rt_complete(&self) -> bool {
        // a listener decodes the same seconds about twice, so these are some three rounds of the text
        const NO_MORE: u8 = 6;
        let came = self.rt_times.iter().take_while(|&&n| n > 0).count();
        let needed = self.rt_end().map_or(16, |end| end / self.rt_part + 1);
        came >= needed || self.rt_times[0] >= NO_MORE && self.rt_times[came..].iter().all(|&n| n == 0)
    }

    pub fn station(&self) -> Option<Station> {
        let pi = self.pi()?;
        let ps: String = self.ps.iter().map(|&c| if c == '\0' { ' ' } else { c }).collect();
        let end = self.rt_end().unwrap_or(64);
        let rt: String = self.rt[..end].iter().map(|&c| if c == '\0' { ' ' } else { c }).collect();
        let mut group_types: Vec<(String, u32)> = self.types.iter().map(|(k, v)| (k.clone(), *v)).collect();
        group_types.sort();
        Some(Station {
            pi,
            ps,
            rt: rt.trim_end().to_string(),
            pty: self.pty.iter().max_by_key(|(_, n)| **n).map(|(p, _)| *p),
            alarm: self.ptys.iter().filter(|p| **p == ALARM).count() >= 4,
            tp: self.tp.0 > self.tp.1,
            ta: self.ta.0 > self.ta.1,
            ecc: self.ecc.iter().max_by_key(|(_, n)| **n).map(|(e, _)| *e),
            pty_name: (self.ptyn_seen != 0).then(|| self.ptyn.iter().map(|&c| if c == '\0' { ' ' } else { c }).collect::<String>().trim().to_string()).filter(|s| !s.is_empty()),
            tmc: self.tmc,
            tmc_messages: self.tmc_messages,
            traffic: self.traffic.traffic(),
            af_mhz: self.af.iter().map(|&c| 87.5 + 0.1 * c as f32).collect(),
            clock: self.clock.clone(),
            groups: self.groups,
            group_types,
            ps_complete: self.ps_seen == 0xF,
            rt_complete: self.rt_complete(),
            artist: self.tagged(ARTIST, end).or_else(|| self.tagged(BAND, end)),
            title: self.tagged(TITLE, end),
            others: self
                .eon
                .iter()
                .filter(|(_, (_, seen))| *seen == 0xF)
                .map(|(&pi, (ps, _))| Other { pi, ps: ps.iter().collect::<String>().trim().to_string() })
                .filter(|o| !o.ps.is_empty())
                .collect(),
        })
    }

    /// The RadioText an RT+ tag marks, while an item runs and once its characters all came, before the text's end.
    fn tagged(&self, ct: u8, end: usize) -> Option<String> {
        let &(start, len) = self.tags.get(&ct)?;
        let chars = self.rt.get(start..start + len)?;
        if !self.running || start + len > end || chars.contains(&'\0') {
            return None;
        }
        let s = chars.iter().collect::<String>().trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

fn clock(b: u16, c: u16, d: u16) -> Clock {
    let mjd = (((b & 3) as i64) << 15) | (c >> 1) as i64;
    let hour = (((c & 1) << 4) | (d >> 12)) as i64;
    let minute = (d >> 6 & 0x3F) as i64;
    let offset = (d & 0x1F) as i32 * 30 * if d >> 5 & 1 == 1 { -1 } else { 1 };
    // MJD 40587 is 1970-01-01
    let utc_ms = ((mjd - 40587) * 86_400 + hour * 3600 + minute * 60) as f64 * 1000.0;
    Clock { utc_ms, offset_min: offset }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;
    use crate::fm::mpx_of;
    use crate::rds_synth::{SynthStation, synth_cs8};

    #[test]
    fn crc_of_a_known_block() {
        // checked by hand against the generator polynomial
        let info = 0x3201u16;
        let check = crc10(info);
        let word = ((info as u32) << 10) | (check ^ 0x0FC) as u32;
        let bits: Vec<u8> = (0..26).rev().map(|i| (word >> i & 1) as u8).collect();
        assert_eq!(find_blocks(&bits), vec![(0, Offset::A, info)]);
    }

    #[test]
    fn decodes_a_synthetic_station_end_to_end() {
        let fs = 2.28e6;
        let st = SynthStation::example(300e3);
        let cs8 = synth_cs8(fs, 3.0, &[st.clone()], 0.02, 7);
        let iq = cs8_to_complex(&cs8);
        let (mpx, fs_mpx, _) = mpx_of(&iq, fs, 300e3);
        let d = decode_mpx(&mpx, fs_mpx);
        assert!((d.pilot_hz - 19e3).abs() < 1.0, "pilot {}", d.pilot_hz);
        assert!(d.pilot_snr_db > 20.0, "pilot snr {}", d.pilot_snr_db);
        let mut acc = Accumulator::new();
        acc.add(&d.groups);
        let s = acc.station().expect("RDS");
        assert_eq!(s.pi, st.pi);
        assert_eq!(s.ps, st.ps);
        assert!(s.ps_complete);
        assert_eq!((&s.rt, s.rt_complete), (&st.rt, true));
        assert_eq!(s.pty, Some(st.pty));
        let c = s.clock.expect("clock");
        assert_eq!(c.offset_min, 60);
    }

    #[test]
    fn reads_the_rtplus_item_and_the_other_programmes() {
        let fs = 2.28e6;
        let rt = "Teraz gra: Zespol Testowy - Demo";
        let st = SynthStation {
            rt: rt.into(),
            tags: vec![(ARTIST, 11, 14), (TITLE, 28, 4)],
            others: vec![(0x3A21, "DRUGI   ".into()), (0x3A31, " TRZECI ".into())],
            ..SynthStation::example(-250e3)
        };
        // the cycle is longer than a capture: two, which the app adds up as here
        let mut acc = Accumulator::new();
        for seed in [3, 11] {
            let iq = cs8_to_complex(&synth_cs8(fs, 3.0, std::slice::from_ref(&st), 0.02, seed));
            let (mpx, fs_mpx, _) = mpx_of(&iq, fs, -250e3);
            acc.add(&decode_mpx(&mpx, fs_mpx).groups);
        }
        let s = acc.station().expect("RDS");
        assert_eq!(s.rt, rt);
        assert_eq!(s.artist.as_deref(), Some("Zespol Testowy"));
        assert_eq!(s.title.as_deref(), Some("Demo"));
        assert_eq!(s.others, vec![Other { pi: 0x3A21, ps: "DRUGI".into() }, Other { pi: 0x3A31, ps: "TRZECI".into() }]);
        // a station without them says nothing of the kind
        let iq = cs8_to_complex(&synth_cs8(fs, 3.0, &[SynthStation::example(-250e3)], 0.02, 3));
        let (mpx, fs_mpx, _) = mpx_of(&iq, fs, -250e3);
        let mut acc = Accumulator::new();
        acc.add(&decode_mpx(&mpx, fs_mpx).groups);
        let s = acc.station().expect("RDS");
        assert_eq!((s.artist, s.title, s.others.len(), s.traffic.len()), (None, None, 0, 0));
    }

    #[test]
    fn reads_the_traffic_messages() {
        let fs = 2.28e6;
        let st = SynthStation { traffic: vec![(701, 1201), (108, 1202), (702, 1203)], ..SynthStation::example(-250e3) };
        let mut acc = Accumulator::new();
        for seed in [3, 11] {
            let iq = cs8_to_complex(&synth_cs8(fs, 3.0, std::slice::from_ref(&st), 0.02, seed));
            let (mpx, fs_mpx, _) = mpx_of(&iq, fs, -250e3);
            acc.add(&decode_mpx(&mpx, fs_mpx).groups);
        }
        let s = acc.station().expect("RDS");
        assert!(s.tmc);
        assert_eq!(s.traffic, vec![Traffic { kind: "roadworks", count: 2 }, Traffic { kind: "jam", count: 1 }]);
    }

    #[test]
    fn rtplus_waits_for_the_whole_text_and_a_running_item() {
        let pi = 0x3A01;
        let text = |seg: u16, s: &[u8; 4]| Group {
            a: pi,
            b: 2 << 12 | seg,
            c: Some(u16::from_be_bytes([s[0], s[1]])),
            d: Some(u16::from_be_bytes([s[2], s[3]])),
        };
        let announce = Group { a: pi, b: 3 << 12 | 11 << 1, c: Some(0), d: Some(RTPLUS_AID) };
        // the artist from character 0, four long; the title from 5, three long
        let tags = |toggle: u16, running: u16| Group {
            a: pi,
            b: 11 << 12 | toggle << 4 | running << 3 | (ARTIST >> 3) as u16,
            c: Some(((ARTIST & 7) as u16) << 13 | 3 << 1 | (TITLE >> 5) as u16),
            d: Some(((TITLE & 0x1F) as u16) << 11 | 5 << 5 | 2),
        };
        let mut acc = Accumulator::new();
        // tags before the announcement mean nothing yet
        acc.add(&[tags(0, 1), text(0, b"ABBA")]);
        assert_eq!(acc.station().unwrap().artist, None);
        acc.add(&[announce, tags(0, 1)]);
        let s = acc.station().unwrap();
        // the title's characters have not all come
        assert_eq!((s.artist.as_deref(), s.title.as_deref()), (Some("ABBA"), None));
        acc.add(&[text(1, b" SOS")]);
        let s = acc.station().unwrap();
        assert_eq!((s.artist.as_deref(), s.title.as_deref()), (Some("ABBA"), Some("SOS")));
        // between items
        acc.add(&[tags(0, 0)]);
        assert_eq!(acc.station().unwrap().title, None);
        // a new RadioText drops the tags of the one before
        acc.add(&[tags(0, 1), Group { b: 2 << 12 | 1 << 4, ..text(0, b"NEWS") }]);
        let s = acc.station().unwrap();
        assert_eq!((s.artist, s.title), (None, None));
    }

    /// Groups 2A of a text cut into parts of four, those of `parts`.
    fn text_groups(text: &str, flag: u16, parts: impl IntoIterator<Item = usize>) -> Vec<Group> {
        let t: Vec<u8> = text.bytes().chain(std::iter::repeat(b' ')).take(64).collect();
        let two = |i: usize| Some(u16::from_be_bytes([t[i], t[i + 1]]));
        parts.into_iter().map(|p| Group { a: 0x3A01, b: 2 << 12 | flag << 4 | p as u16, c: two(4 * p), d: two(4 * p + 2) }).collect()
    }

    #[test]
    fn a_text_is_whole_once_every_part_came_up_to_its_end() {
        let text = |acc: &Accumulator| acc.station().map(|s| (s.rt, s.rt_complete)).unwrap();
        let mut acc = Accumulator::new();
        // "News every hour" and its end are parts 0 to 3
        acc.add(&text_groups("News every hour\r", 0, [2, 3]));
        assert_eq!(text(&acc), ("        ry hour".into(), false));
        acc.add(&text_groups("News every hour\r", 0, [0]));
        assert!(!text(&acc).1);
        acc.add(&text_groups("News every hour\r", 0, [1]));
        assert_eq!(text(&acc), ("News every hour".into(), true));
        // the next one, announced by the flag
        acc.add(&text_groups("Jazz\r", 1, [0]));
        assert_eq!(text(&acc), ("Jazz".into(), false));
        acc.add(&text_groups("Jazz\r", 1, [1]));
        assert_eq!(text(&acc), ("Jazz".into(), true));
        // one that fills all the room has no end to mark
        let long = "A text that takes all of the sixty-four characters there are...!";
        acc.add(&text_groups(long, 0, 0..15));
        assert!(!text(&acc).1);
        acc.add(&text_groups(long, 0, [15]));
        assert_eq!(text(&acc), (long.into(), true));
    }

    #[test]
    fn a_text_changed_without_the_flag_is_not_mixed_with_the_one_before() {
        let mut acc = Accumulator::new();
        acc.add(&text_groups("Now: one song\r", 0, 0..4));
        assert!(acc.station().unwrap().rt_complete);
        // the beginning is the same, so the third part is the first to tell
        acc.add(&text_groups("Now: another song, longer\r", 0, 0..3));
        let s = acc.station().unwrap();
        assert!(!s.rt_complete && !s.rt.contains("one"), "{:?}", s.rt);
        acc.add(&text_groups("Now: another song, longer\r", 0, 0..7));
        let s = acc.station().unwrap();
        assert_eq!((s.rt.as_str(), s.rt_complete), ("Now: another song, longer", true));
    }

    #[test]
    fn a_short_text_without_an_end_is_whole_after_a_few_rounds() {
        let mut acc = Accumulator::new();
        // the third part is missed twice, and nothing says that there are only four
        for parts in [vec![0, 1, 3], vec![0, 1, 3], vec![0, 1, 2, 3], vec![0, 1, 2, 3], vec![0, 2, 3]] {
            acc.add(&text_groups("Twelve and four.", 0, parts));
            assert!(!acc.station().unwrap().rt_complete);
        }
        acc.add(&text_groups("Twelve and four.", 0, 0..4));
        let s = acc.station().unwrap();
        assert_eq!((s.rt.as_str(), s.rt_complete), ("Twelve and four.", true));
    }

    #[test]
    fn reads_country_code_programme_type_name_and_the_traffic_service() {
        let pi = 0x3A01;
        let g = |b: u16, c: u16, d: u16| Group { a: pi, b, c: Some(c), d: Some(d) };
        let mut acc = Accumulator::new();
        acc.add(&[
            // 1A, block C variant 0: extended country code 0xE2
            g(1 << 12, 0x00E2, 0x1234),
            // 3A announces TMC (AID 0xCD46) on the 8A groups
            g(3 << 12 | 8 << 1, 0, TMC_AID),
            // an 8A traffic message, heard once
            g(8 << 12 | 8, 701, 0xBEEF),
            // 10A programme type name "ROCK" over its two segments
            g(10 << 12, u16::from_be_bytes([b'R', b'O']), u16::from_be_bytes([b'C', b'K'])),
            g(10 << 12 | 1, u16::from_be_bytes([b' ', b' ']), u16::from_be_bytes([b' ', b' '])),
        ]);
        let s = acc.station().expect("RDS");
        assert_eq!(s.ecc, Some(0xE2));
        assert_eq!(s.pty_name.as_deref(), Some("ROCK"));
        assert!(s.tmc);
        assert_eq!((s.tmc_messages, s.traffic), (1, vec![]));
        // a station that sends none of these says so
        let mut bare = Accumulator::new();
        bare.add(&[g(0, 0, 0)]);
        let s = bare.station().expect("RDS");
        assert_eq!((s.ecc, s.pty_name, s.tmc), (None, None, false));
    }

    #[test]
    fn an_alarm_is_what_the_latest_groups_say() {
        let of = |pty: u16, n: usize| vec![Group { a: 0x3A01, b: 2 << 12 | pty << 5, c: None, d: None }; n];
        let mut acc = Accumulator::new();
        acc.add(&of(10, 500));
        assert!(!acc.station().unwrap().alarm);
        // one group misread
        acc.add(&of(31, 1));
        acc.add(&of(10, 1));
        assert!(!acc.station().unwrap().alarm);
        acc.add(&of(31, 6));
        let s = acc.station().unwrap();
        assert_eq!((s.alarm, s.pty), (true, Some(10)));
        acc.add(&of(10, 3));
        assert!(!acc.station().unwrap().alarm);
        // a test of it has a type of its own
        acc.add(&of(30, 9));
        assert!(!acc.station().unwrap().alarm);
    }

    #[test]
    fn no_station_means_no_pilot_and_no_groups() {
        let fs = 2.28e6;
        let cs8 = synth_cs8(fs, 1.0, &[], 0.05, 3);
        let (mpx, fs_mpx, _) = mpx_of(&cs8_to_complex(&cs8), fs, 300e3);
        let d = decode_mpx(&mpx, fs_mpx);
        assert!(d.pilot_snr_db < 6.0, "pilot snr {}", d.pilot_snr_db);
        assert!(d.groups.is_empty());
    }

    #[test]
    fn bits_of_noise_are_no_group() {
        // of 6000 stretches of noise like this one 11 have blocks A and B in a row by chance; this is the first
        let mut state = 467u64;
        let mut uniform = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        };
        let mpx: Vec<f32> = (0..342_000).map(|_| uniform() + uniform() + uniform()).collect();
        let d = decode_mpx(&mpx, 228e3);
        assert!(d.pilot_snr_db < 2.0, "pilot snr {}", d.pilot_snr_db);
        assert!(d.groups.is_empty(), "{:?}", d.groups);
    }
}
