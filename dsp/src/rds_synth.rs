//! Synthetic FM broadcast stations with stereo pilot and RDS, as int8 cs8 like HackRF records. Used by the tests
//! and by `examples/rds_synth.rs`.

use crate::rds::{RTPLUS_AID, TMC_AID, crc10};

#[derive(Clone, Debug)]
pub struct SynthStation {
    /// Offset from the capture centre, Hz.
    pub offset_hz: f64,
    pub pi: u16,
    /// Exactly 8 characters.
    pub ps: String,
    /// Up to 64 ASCII characters.
    pub rt: String,
    pub pty: u8,
    /// Amplitude relative to full scale.
    pub level: f32,
    /// RadioText+ tags (content type, start, length), up to two, sent in 11A after a 3A announcement.
    pub tags: Vec<(u8, u8, u8)>,
    /// The broadcaster's other programmes (PI, name of exactly 8 characters), sent in 14A.
    pub others: Vec<(u16, String)>,
    /// Traffic messages (event, place), sent twice each in 8A.
    pub traffic: Vec<(u16, u16)>,
}

impl SynthStation {
    pub fn example(offset_hz: f64) -> Self {
        Self {
            offset_hz,
            pi: 0x3201,
            ps: "DEMO RDS".into(),
            rt: "A synthetic station to test the decoder".into(),
            pty: 10,
            level: 0.5,
            tags: Vec::new(),
            others: Vec::new(),
            traffic: Vec::new(),
        }
    }
}

const WORDS: [u16; 4] = [0x0FC, 0x198, 0x168, 0x1B4]; // offsets A, B, C, D

/// Group sequence like a real station's: the name (0A, 4 segments) interleaved with RadioText (2A, 16
/// segments), so the name repeats four times per cycle, RT+ (3A once, 11A after every fourth segment), traffic messages
/// (8A, among the others, so that a short capture has one) and EON (14A) where the station has them, then the clock (4A).
fn groups(st: &SynthStation) -> Vec<[u16; 4]> {
    let ps = st.ps.as_bytes();
    let mut rt: Vec<u8> = st.rt.bytes().collect();
    if rt.len() < 64 {
        rt.push(0x0D);
    }
    rt.resize(64, b' ');
    let b_common = ((st.pty as u16) << 5) | (1 << 10); // TP=1
    let mut g = Vec::new();
    // a message of one group with an extent of 1, twice in a row
    let mut traffic = st.traffic.iter().map(|&(event, place)| [[st.pi, (8 << 12) | b_common | 8, 1 << 11 | event, place]; 2]);
    for seg in 0..16u16 {
        let ps_seg = seg % 4;
        let b = b_common | ps_seg | (1 << 3); // music/speech = music
        let c = (224 + 2) << 8 | 35; // "2 AFs" + 91.0 MHz
        let d = (ps[2 * ps_seg as usize] as u16) << 8 | ps[2 * ps_seg as usize + 1] as u16;
        g.push([st.pi, b, c, d]);
        let b = (2 << 12) | b_common | seg;
        let s = seg as usize * 4;
        g.push([st.pi, b, (rt[s] as u16) << 8 | rt[s + 1] as u16, (rt[s + 2] as u16) << 8 | rt[s + 3] as u16]);
        if !st.tags.is_empty() && seg % 4 == 3 {
            g.push(rtplus(st, b_common));
        }
        if seg % 4 == 1 {
            g.extend(traffic.next().into_iter().flatten());
        }
    }
    if !st.tags.is_empty() {
        g.insert(0, [st.pi, (3 << 12) | b_common | 11 << 1, 0, RTPLUS_AID]);
    }
    for (pi, name) in &st.others {
        let n = name.as_bytes();
        for seg in 0..4 {
            g.push([st.pi, (14 << 12) | b_common | seg as u16, (n[2 * seg] as u16) << 8 | n[2 * seg + 1] as u16, *pi]);
        }
    }
    g.extend(traffic.flatten());
    if !st.traffic.is_empty() {
        g.push([st.pi, (3 << 12) | b_common | 8 << 1, 1 << 6, TMC_AID]);
    }
    // 2026-12-03 12:30 UTC, local offset +60 min; MJD 61377
    let mjd: u32 = 61377;
    let (hour, minute) = (12u16, 30u16);
    let b = (4 << 12) | b_common | (mjd >> 15) as u16 & 3;
    let c = ((mjd & 0x7FFF) << 1) as u16 | (hour >> 4);
    let d = (hour & 0xF) << 12 | minute << 6 | 2; // +2 × 30 min
    g.push([st.pi, b, c, d]);
    g
}

/// An RT+ group (11A) with the station's tags: item running, toggle 0.
fn rtplus(st: &SynthStation, b_common: u16) -> [u16; 4] {
    let tag = |i: usize| st.tags.get(i).map_or((0, 0, 0), |&(ct, s, l)| (ct as u16, s as u16, l as u16 - 1));
    let ((ct1, s1, l1), (ct2, s2, l2)) = (tag(0), tag(1));
    let b = (11 << 12) | b_common | 1 << 3 | ct1 >> 3;
    let c = (ct1 & 7) << 13 | s1 << 7 | l1 << 1 | ct2 >> 5;
    let d = (ct2 & 0x1F) << 11 | s2 << 5 | l2 & 0x1F;
    [st.pi, b, c, d]
}

/// Differentially encoded RDS bits of the group cycle, repeated to fill `count` bits, starting `start` bits in
/// (on a group boundary), so captures do not all begin at the same group.
fn bitstream(st: &SynthStation, count: usize, start: usize) -> Vec<u8> {
    let mut data = Vec::new();
    for grp in groups(st) {
        for (info, word) in grp.iter().zip(WORDS) {
            let block = ((*info as u32) << 10) | (crc10(*info) ^ word) as u32;
            data.extend((0..26).rev().map(|i| (block >> i & 1) as u8));
        }
    }
    let mut out = Vec::with_capacity(count);
    let mut prev = 0u8;
    let start = start % (data.len() / 104) * 104;
    for i in 0..count {
        prev ^= data[(start + i) % data.len()];
        out.push(prev);
    }
    out
}

/// `seconds` of IQ at `fs` with the given stations plus complex white noise of amplitude `noise`.
pub fn synth_cs8(fs: f64, seconds: f64, stations: &[SynthStation], noise: f32, seed: u64) -> Vec<u8> {
    let n = (fs * seconds) as usize;
    let mut iq = vec![(0f32, 0f32); n];
    for st in stations {
        let bits = bitstream(st, (seconds * 1187.5) as usize + 4, (seed as usize).wrapping_mul(7919));
        let mut fm_phase = 0f64;
        for (i, v) in iq.iter_mut().enumerate() {
            let t = i as f64 / fs;
            let pilot = 2.0 * std::f64::consts::PI * 19e3 * t;
            let bitpos = 19e3 * t / 16.0; // one RDS bit = 16 pilot periods
            let k = bitpos.floor() as usize;
            let half = if bitpos - (k as f64) < 0.5 { 1.0 } else { -1.0 };
            let sym = if bits[k] == 1 { half } else { -half };
            let mpx = 0.5 * (2.0 * std::f64::consts::PI * 1e3 * t).sin() // mono tone
                + 0.09 * pilot.cos()
                + 0.05 * sym * (3.0 * pilot).cos();
            fm_phase += 2.0 * std::f64::consts::PI * 75e3 * mpx / fs;
            let ph = fm_phase + 2.0 * std::f64::consts::PI * st.offset_hz * t;
            v.0 += st.level * ph.cos() as f32;
            v.1 += st.level * ph.sin() as f32;
        }
    }
    let mut state = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    let mut gauss = move || {
        let mut u = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        let (a, b) = (u(), u());
        ((-2.0 * a.ln()).sqrt() * (2.0 * std::f64::consts::PI * b).cos()) as f32
    };
    let q = |v: f32| (v * 127.0).round().clamp(-127.0, 127.0) as i8 as u8;
    iq.iter().flat_map(|&(i, qv)| [q(i + noise * gauss()), q(qv + noise * gauss())]).collect()
}
