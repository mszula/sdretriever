//! DAB (transmission mode I) from a capture at 2.048 MS/s: the ensemble's name and its stations from the Fast
//! Information Channel. Written from ETSI EN 300 401 V2.1.1.
//! The chain: null symbol every 96 ms (frame start), fractional frequency offset from the cyclic
//! prefix, integer offset from the phase reference symbol (clause 14.3.2), FFT of symbols 1–4, differential QPSK
//! (14.7), frequency de-interleaving (14.6.1), the 4 FIC codewords of a frame (14.4.1), depuncturing (PI 16, 15,
//! tail; 11.1.2, 11.2.1), Viterbi on the 1/4 mother code (133, 171, 145, 133), energy dispersal (x^9 + x^5 + 1,
//! 10.2), FIB CRC (5.2.1), and the FIGs: 0/1 sub-channels, 0/2 services, 1/0 ensemble label, 1/1 service labels.
//! Labels use the EBU Latin repertoire of ETSI TS 101 756 (charset 0) or UTF-8 (charset 15). Transmitters are named by
//! their TII signal in the null symbol (14.8).

use std::collections::BTreeMap;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::dab_audio::{Protection, SubChannel};
use crate::dab_warnings::fig15;
use crate::fm::Mixer;

pub const FS: f64 = 2_048_000.0;
pub(crate) const N: usize = 2048;
pub(crate) const NG: usize = 504;
pub(crate) const NS: usize = N + NG;
pub(crate) const NNULL: usize = 2656;
pub(crate) const FRAME: usize = NNULL + 76 * NS;
pub(crate) const K: usize = 1536;
pub(crate) const FIC_BITS: usize = 2304;

// ---------- tables ----------

/// Mode I phase reference: (k', i, n) for each 32-carrier range, from k = -768 upward (table 23).
const PRS_RANGES: [(i32, usize, u32); 48] = [
    (-768, 0, 1), (-736, 1, 2), (-704, 2, 0), (-672, 3, 1), (-640, 0, 3), (-608, 1, 2), (-576, 2, 2), (-544, 3, 3),
    (-512, 0, 2), (-480, 1, 1), (-448, 2, 2), (-416, 3, 3), (-384, 0, 1), (-352, 1, 2), (-320, 2, 3), (-288, 3, 3),
    (-256, 0, 2), (-224, 1, 2), (-192, 2, 2), (-160, 3, 1), (-128, 0, 1), (-96, 1, 3), (-64, 2, 1), (-32, 3, 2),
    (1, 0, 3), (33, 3, 1), (65, 2, 1), (97, 1, 1), (129, 0, 2), (161, 3, 2), (193, 2, 1), (225, 1, 0),
    (257, 0, 2), (289, 3, 2), (321, 2, 3), (353, 1, 3), (385, 0, 0), (417, 3, 2), (449, 2, 1), (481, 1, 3),
    (513, 0, 3), (545, 3, 3), (577, 2, 3), (609, 1, 0), (641, 0, 3), (673, 3, 0), (705, 2, 1), (737, 1, 1),
];

/// h_{i,j} (table 24); the second 16 columns repeat the first.
const H: [[u32; 16]; 4] = [
    [0, 2, 0, 0, 0, 0, 1, 1, 2, 0, 0, 0, 2, 2, 1, 1],
    [0, 3, 2, 3, 0, 1, 3, 0, 2, 1, 2, 3, 2, 3, 3, 0],
    [0, 0, 0, 2, 0, 2, 1, 3, 2, 2, 0, 2, 2, 0, 1, 3],
    [0, 1, 2, 1, 0, 3, 3, 2, 2, 3, 2, 1, 2, 1, 3, 2],
];

/// The phase reference symbol's value on carrier k (k = -768..=768, 0 is empty).
pub(crate) fn prs(k: i32) -> Complex32 {
    if k == 0 {
        return Complex32::new(0.0, 0.0);
    }
    let r = PRS_RANGES.iter().rev().find(|r| k >= r.0).expect("k in range");
    let phase = std::f32::consts::FRAC_PI_2 * (H[r.1][((k - r.0) % 16) as usize] + r.2) as f32;
    Complex32::from_polar(1.0, phase)
}

/// Carrier of the n-th QPSK symbol (14.6.1).
pub(crate) fn interleaving() -> Vec<i32> {
    let mut out = Vec::with_capacity(K);
    let mut p = 0usize;
    for i in 0..2048 {
        if i > 0 {
            p = (13 * p + 511) % 2048;
        }
        if (256..=1792).contains(&p) && p != 1024 {
            out.push(p as i32 - 1024);
        }
    }
    out
}

const PI_15: u32 = 0b1110_1110_1110_1110_1110_1110_1110_1100;
const PI_16: u32 = 0b1110_1110_1110_1110_1110_1110_1110_1110;
pub(crate) const PI_TAIL: u32 = 0b1100_1100_1100_1100_1100_1100;

/// Which of the 3096 mother-code bits of an FIC codeword are sent (11.2.1): 21 blocks with PI 16, 3 with PI 15,
/// then the 24 tail bits.
pub(crate) fn fic_puncturing() -> Vec<bool> {
    let mut keep = Vec::with_capacity(3096);
    for block in 0..24 {
        let v = if block < 21 { PI_16 } else { PI_15 };
        for _ in 0..4 {
            keep.extend((0..32).map(|i| v >> (31 - i) & 1 == 1));
        }
    }
    keep.extend((0..24).map(|i| PI_TAIL >> (23 - i) & 1 == 1));
    keep
}

/// Energy dispersal PRBS (10.1): x^9 + x^5 + 1 from all ones.
pub(crate) fn prbs(n: usize) -> Vec<u8> {
    let mut reg: u16 = 0x1FF;
    (0..n)
        .map(|_| {
            let b = ((reg >> 8) ^ (reg >> 4)) as u8 & 1;
            reg = ((reg << 1) | b as u16) & 0x1FF;
            b
        })
        .collect()
}

/// Mother code outputs (x0, x1, x2, x3) for input `a` with the six previous inputs in `s` (bit 0 = a_{i-1}).
pub(crate) fn encode_step(s: usize, a: usize) -> [u8; 4] {
    let bit = |d: usize| if d == 0 { a } else { s >> (d - 1) & 1 };
    let x0 = bit(0) ^ bit(2) ^ bit(3) ^ bit(5) ^ bit(6);
    let x1 = bit(0) ^ bit(1) ^ bit(2) ^ bit(3) ^ bit(6);
    let x2 = bit(0) ^ bit(1) ^ bit(4) ^ bit(6);
    [x0 as u8, x1 as u8, x2 as u8, x0 as u8]
}

/// Soft Viterbi for the 1/4 mother code, terminated in state 0. `soft`: +1 for a 0 bit, -1 for a 1, 0 unknown.
pub(crate) fn viterbi(soft: &[f32], info_bits: usize) -> Vec<u8> {
    let steps = info_bits + 6;
    let outs: Vec<[[f32; 4]; 2]> = (0..64)
        .map(|s| [0, 1].map(|a| encode_step(s, a).map(|x| 1.0 - 2.0 * x as f32)))
        .collect();
    let mut metric = [f32::MIN; 64];
    metric[0] = 0.0;
    let mut decisions = vec![[0u8; 64]; steps];
    for t in 0..steps {
        let r = &soft[4 * t..4 * t + 4];
        let mut next = [f32::MIN; 64];
        for s in 0..64 {
            if metric[s] == f32::MIN {
                continue;
            }
            for a in 0..2 {
                if t >= info_bits && a == 1 {
                    continue; // the tail is zeros
                }
                let o = &outs[s][a];
                let m = metric[s] + r[0] * o[0] + r[1] * o[1] + r[2] * o[2] + r[3] * o[3];
                let ns = ((s << 1) | a) & 63;
                if m > next[ns] {
                    next[ns] = m;
                    decisions[t][ns] = (s >> 5) as u8; // the bit that falls out tells the predecessor
                }
            }
        }
        metric = next;
    }
    let mut s = 0usize;
    let mut bits = vec![0u8; steps];
    for t in (0..steps).rev() {
        bits[t] = (s & 1) as u8;
        s = (s >> 1) | ((decisions[t][s] as usize) << 5);
    }
    bits.truncate(info_bits);
    bits
}

/// CRC-16 of a FIB (x^16 + x^12 + x^5 + 1, from all ones, complemented).
pub fn fib_crc(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    !crc
}

/// Complete EBU Latin based repertoire (ETSI TS 101 756, table C.1); '\0' for the reserved codes.
const EBU_LATIN: [char; 256] = {
    const S: &str = "\0ĘĮŲĂĖĎȘȚĊ\0\0ĠĹŻŃąęįųăėďșțċŇĚġĺż\0 !\"#ł%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[Ů]Ł_\
Ąabcdefghijklmnopqrstuvwxyz«ů»ĽĦáàéèíìóòúùÑÇŞß¡Ÿâäêëîïôöûüñçşğıÿ\
ĶŅ©ĢĞěňőŐ€£$ĀĒĪŪķņĻģļİńűŰ¿ľ°āēīūÁÀÉÈÍÌÓÒÚÙŘČŠŽÐĿÂÄÊËÎÏÔÖÛÜřčšžđŀÃÅÆŒŷÝÕØÞŊŔĆŚŹŤðãåæœŵýõøþŋŕćśźťħ";
    let b = S.as_bytes();
    let mut out = ['\0'; 256];
    let (mut i, mut n) = (0, 0);
    while i < b.len() {
        // decode one UTF-8 character by hand (const context)
        let (c, len) = if b[i] < 0x80 {
            (b[i] as u32, 1)
        } else if b[i] < 0xE0 {
            (((b[i] as u32 & 0x1F) << 6) | (b[i + 1] as u32 & 0x3F), 2)
        } else {
            (((b[i] as u32 & 0x0F) << 12) | ((b[i + 1] as u32 & 0x3F) << 6) | (b[i + 2] as u32 & 0x3F), 3)
        };
        out[n] = match char::from_u32(c) {
            Some(ch) => ch,
            None => '\0',
        };
        n += 1;
        i += len;
    }
    assert!(n == 256);
    out
};

pub(crate) fn label_text(charset: u8, bytes: &[u8]) -> String {
    let s: String = match charset {
        15 => String::from_utf8_lossy(bytes).into_owned(),
        0 => bytes.iter().map(|&b| EBU_LATIN[b as usize]).filter(|&c| c != '\0').collect(),
        _ => bytes.iter().map(|&b| b as char).collect(), // ISO 8859-1 for anything else
    };
    s.trim_end().to_string()
}

/// The abbreviated label: the characters whose flag bit is set (b15 = first character).
fn short_label(label_bytes: &[u8], charset: u8, flags: u16) -> Option<String> {
    if flags == 0 {
        return None;
    }
    let picked: Vec<u8> = label_bytes.iter().enumerate().filter(|(i, _)| flags >> (15 - i) & 1 == 1).map(|(_, &b)| b).collect();
    Some(label_text(charset, &picked)).filter(|s| !s.is_empty())
}

// ---------- the report ----------

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Service {
    /// Service Identifier, hex ("3201" for a programme service, 8 digits for data).
    pub sid: String,
    pub label: Option<String>,
    pub short: Option<String>,
    /// "dab+" (HE-AAC), "dab" (MPEG Layer II), "data", or None until FIG 0/2 came.
    pub kind: Option<String>,
    pub subchannel: Option<u8>,
    pub bitrate_kbps: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Frames found by their null symbol.
    pub frames: u32,
    /// FIBs decoded, and of those with a good CRC.
    pub fibs: u32,
    pub fibs_ok: u32,
    /// How far power falls in the null symbol, dB.
    pub null_db: f32,
    /// Carrier offset measured (fine + whole carriers), Hz.
    pub freq_offset_hz: f64,
    pub ensemble_id: Option<String>,
    pub ensemble: Option<String>,
    pub ensemble_short: Option<String>,
    pub services: Vec<Service>,
    /// The ensemble takes part in the emergency warning system, and warnings on the air right now.
    pub ews: bool,
    pub warnings: Vec<crate::dab_warnings::Warning>,
    pub seconds: f32,
    /// Transmitters named by their TII signal, strongest first.
    pub tii: Vec<Tii>,
    /// The changes of phase between symbols 1 to 4 of the frames, each carrier against its own level.
    #[serde(skip)]
    pub constellation: Option<crate::constellation::Constellation>,
}

/// A transmitter of the ensemble, by the TII it sends in the null symbol (14.8).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tii {
    /// The pattern number, the MainId (0 to 69).
    pub main: u8,
    /// The comb number, the SubId (0 to 23).
    pub sub: u8,
    /// Against the strongest transmitter heard, dB.
    pub db: f32,
}

#[derive(Default)]
pub(crate) struct Fic {
    pub(crate) ensemble_id: Option<u16>,
    pub(crate) ensemble: Option<(String, Option<String>)>,
    pub(crate) services: BTreeMap<u32, Service>,
    /// SubChId → bit rate.
    bitrates: BTreeMap<u8, u32>,
    /// SubChId → where the sub-channel sits in the CIF and how it is protected (FIG 0/1).
    pub(crate) subchannels: BTreeMap<u8, SubChannel>,
    pub(crate) warnings: crate::dab_warnings::Warnings,
}

impl Fic {
    fn service(&mut self, sid: u32, wide: bool) -> &mut Service {
        self.services.entry(sid).or_insert_with(|| Service { sid: if wide { format!("{sid:08X}") } else { format!("{sid:04X}") }, ..Default::default() })
    }

    /// One FIC codeword's soft bits (2304, punctured): its three FIBs decoded and the good ones taken in.
    /// Returns (FIBs, of those with a good CRC).
    pub(crate) fn codeword(&mut self, cw: &[f32], keep: &[bool], scramble: &[u8]) -> (u32, u32) {
        let mut mother = vec![0f32; keep.len()];
        let mut it = cw.iter();
        for (m, &k) in mother.iter_mut().zip(keep) {
            if k {
                *m = *it.next().unwrap_or(&0.0);
            }
        }
        let bits = viterbi(&mother, 768);
        let bits: Vec<u8> = bits.iter().zip(scramble).map(|(a, b)| a ^ b).collect();
        let (mut n, mut ok) = (0, 0);
        self.warnings.pass(3);
        for fib in bits.chunks_exact(256) {
            n += 1;
            let bytes: Vec<u8> = fib.chunks_exact(8).map(|c| c.iter().fold(0u8, |v, &b| v << 1 | b)).collect();
            if fib_crc(&bytes[..30]) == u16::from_be_bytes([bytes[30], bytes[31]]) {
                ok += 1;
                self.add_fib(&bytes[..30]);
            }
        }
        (n, ok)
    }

    /// The stations so far, by label, with their bit rates.
    pub(crate) fn service_list(&self) -> Vec<Service> {
        let mut services: Vec<Service> = self.services.values().cloned().collect();
        for s in &mut services {
            s.bitrate_kbps = s.subchannel.and_then(|c| self.bitrates.get(&c).copied());
        }
        services.sort_by(|a, b| a.label.cmp(&b.label));
        services
    }

    /// One FIB's FIGs (30 bytes, CRC already checked).
    fn add_fib(&mut self, fib: &[u8]) {
        let mut i = 0;
        while i < 30 {
            let (kind, len) = (fib[i] >> 5, (fib[i] & 0x1F) as usize);
            if fib[i] == 0xFF || len == 0 || i + 1 + len > 30 {
                break;
            }
            let d = &fib[i + 1..i + 1 + len];
            match kind {
                0 => self.fig0(d),
                1 => self.fig1(d),
                _ => {}
            }
            i += 1 + len;
        }
    }

    fn fig0(&mut self, d: &[u8]) {
        let (cn, pd, ext) = (d[0] >> 7 & 1, d[0] >> 5 & 1, d[0] & 0x1F);
        let b = &d[1..];
        self.warnings.fig(d[0], b);
        match ext {
            0 if b.len() >= 2 => self.ensemble_id = Some(u16::from_be_bytes([b[0], b[1]])),
            // sub-channels: start address, size and protection; the short form (UEP) is an index into table 8
            1 if cn == 0 => {
                let mut j = 0;
                while j + 3 <= b.len() {
                    let id = b[j] >> 2;
                    let start = ((b[j] as u16 & 3) << 8) | b[j + 1] as u16;
                    let sub = if b[j + 2] & 0x80 == 0 {
                        let index = b[j + 2] & 0x3F;
                        j += 3;
                        // the table switch (b6) picks a table nobody defined yet
                        (b[j - 1] & 0x40 == 0).then(|| SubChannel::uep(id, start, index))
                    } else {
                        if j + 4 > b.len() {
                            break;
                        }
                        let option = b[j + 2] >> 4 & 7;
                        let level = b[j + 2] >> 2 & 3;
                        let size = ((b[j + 2] as u16 & 3) << 8) | b[j + 3] as u16;
                        j += 4;
                        (option <= 1).then_some(SubChannel { id, start, size, protection: Protection::Eep { b: option == 1, level } })
                    };
                    if let Some(sub) = sub {
                        if let Some(r) = sub.bitrate_kbps() {
                            self.bitrates.insert(id, r);
                        }
                        self.subchannels.insert(id, sub);
                    }
                }
            }
            // services and their primary component
            2 if cn == 0 => {
                let wide = pd == 1;
                let sid_len = if wide { 4 } else { 2 };
                let mut j = 0;
                while j + sid_len < b.len() {
                    let sid = b[j..j + sid_len].iter().fold(0u32, |v, &x| v << 8 | x as u32);
                    let ncomp = (b[j + sid_len] & 0x0F) as usize;
                    let comps = j + sid_len + 1;
                    if comps + 2 * ncomp > b.len() {
                        break;
                    }
                    for c in 0..ncomp {
                        let (x, y) = (b[comps + 2 * c], b[comps + 2 * c + 1]);
                        let primary = y >> 1 & 1 == 1;
                        if !primary && ncomp > 1 {
                            continue;
                        }
                        let (tmid, ty, subch) = (x >> 6, x & 0x3F, y >> 2);
                        let kind = match (tmid, ty) {
                            (0, 63) => "dab+",
                            (0, 0) => "dab",
                            _ => "data",
                        };
                        let s = self.service(sid, wide);
                        s.kind = Some(kind.into());
                        if tmid != 3 {
                            s.subchannel = Some(subch);
                        }
                    }
                    j = comps + 2 * ncomp;
                }
            }
            _ => {}
        }
    }

    fn fig1(&mut self, d: &[u8]) {
        let (charset, ext) = (d[0] >> 4, d[0] & 7);
        let b = &d[1..];
        let (id_len, wide) = match ext {
            0 | 1 => (2, false),
            5 => (4, true),
            _ => return,
        };
        if b.len() < id_len + 18 {
            return;
        }
        let id = b[..id_len].iter().fold(0u32, |v, &x| v << 8 | x as u32);
        let raw = &b[id_len..id_len + 16];
        let flags = u16::from_be_bytes([b[id_len + 16], b[id_len + 17]]);
        let label = label_text(charset, raw);
        let short = short_label(raw, charset, flags);
        if ext == 0 {
            self.ensemble_id.get_or_insert(id as u16);
            self.ensemble = Some((label, short));
        } else {
            let s = self.service(id, wide);
            s.label = Some(label);
            s.short = short;
        }
    }
}

// ---------- receiver ----------

pub(crate) fn median(v: &mut [f32]) -> f32 {
    let m = v.len() / 2;
    *v.select_nth_unstable_by(m, f32::total_cmp).1
}

/// Starts of null symbols: power over a null's length dips at one place every 96 ms.
fn null_starts(x: &[Complex32]) -> (Vec<usize>, f32) {
    if x.len() < FRAME + NNULL {
        return (Vec::new(), 0.0);
    }
    // sample power clipped at ten times the median: impulsive interference (spikes a thousand times the
    // background) would otherwise make any stretch between two spikes look like a null; an OFDM sample rarely
    // goes that high (its power is exponential: above 7× the mean once in a thousand)
    let mut some: Vec<f32> = x.iter().step_by(16).map(|v| v.norm_sqr()).collect();
    let clip = if some.is_empty() { f32::INFINITY } else { 10.0 * median(&mut some) };
    let mut cum = vec![0f64; x.len() + 1];
    for (i, v) in x.iter().enumerate() {
        cum[i + 1] = cum[i] + v.norm_sqr().min(clip) as f64;
    }
    let win = |i: usize| (cum[i + NNULL] - cum[i]) / NNULL as f64;
    // the power just before and after a null: a real null is a hole between symbols (a mean over the whole
    // capture would let a few strong impulses make any ordinary stretch look like a dip)
    let around = |i: usize| -> f64 {
        let before = if i >= 2 * NS { (cum[i] - cum[i - 2 * NS]) / (2 * NS) as f64 } else { f64::INFINITY };
        let after = if i + NNULL + 2 * NS <= x.len() { (cum[i + NNULL + 2 * NS] - cum[i + NNULL]) / (2 * NS) as f64 } else { f64::INFINITY };
        let m = before.min(after);
        if m.is_finite() { m } else { 0.0 }
    };
    let first = (0..FRAME.min(x.len() - NNULL)).min_by(|&a, &b| win(a).total_cmp(&win(b))).unwrap_or(0);
    let mut out = Vec::new();
    let mut depth = Vec::new();
    let mut at = first;
    loop {
        // follow the frame clock, allowing for the two crystals' difference
        let lo = at.saturating_sub(64);
        let hi = (at + 64).min(x.len().saturating_sub(NNULL + 1));
        if lo > hi {
            break;
        }
        let best = (lo..=hi).min_by(|&a, &b| win(a).total_cmp(&win(b))).unwrap();
        let ratio = win(best) / around(best).max(1e-12);
        if ratio > 0.25 {
            // no 6 dB dip: not a null symbol
            if out.is_empty() && at == first {
                return (Vec::new(), (-10.0 * ratio.max(1e-6).log10()) as f32);
            }
        } else {
            out.push(best);
            depth.push(-10.0 * ratio.max(1e-6).log10());
        }
        at = best + FRAME;
        if at + NNULL + 5 * NS > x.len() {
            break;
        }
    }
    let d = if depth.is_empty() { 0.0 } else { depth.iter().sum::<f64>() / depth.len() as f64 };
    (out, d as f32)
}

/// Where symbol 1's prefix really starts relative to the null-based guess, from the prefix correlation over the
/// first symbols; and the fractional carrier offset from its phase.
pub(crate) fn fine_timing(x: &[Complex32], start: usize) -> (isize, f64) {
    let mut best = (0isize, 0f32, Complex32::new(0.0, 0.0));
    for d in -96isize..=96 {
        let mut acc = Complex32::new(0.0, 0.0);
        let mut mag = 0f32;
        for l in 0..8 {
            let p = (start + NNULL + l * NS) as isize + d;
            if p < 0 || p as usize + NS > x.len() {
                break;
            }
            let p = p as usize;
            let c: Complex32 = (0..NG).map(|m| x[p + m] * x[p + m + N].conj()).sum();
            mag += c.norm();
            acc += c;
        }
        if mag > best.1 {
            best = (d, mag, acc);
        }
    }
    (best.0, -(best.2.arg() as f64) * FS / (2.0 * std::f64::consts::PI * N as f64))
}

/// Carriers -768..=768 (index k + 768) of the symbol starting (prefix included) at `p`.
pub(crate) fn carriers(x: &[Complex32], p: usize, fft: &dyn rustfft::Fft<f32>) -> Vec<Complex32> {
    // start the window in the middle of the prefix: a timing error then only turns phases, the same way in
    // consecutive symbols, and the differential demodulation does not see it
    let mut buf: Vec<Complex32> = x[p + NG / 2..p + NG / 2 + N].to_vec();
    fft.process(&mut buf);
    (-768i32..=768).map(|k| buf[((k + N as i32) % N as i32) as usize]).collect()
}

/// Whole-carrier offset: the phase reference symbol against its known values, compared carrier to neighbour
/// (a timing slope and the channel cancel out).
pub(crate) fn integer_offset(prs_rx: &[Complex32], prs_ref: &[Complex32]) -> i32 {
    let score = |s: i32| -> f32 {
        let mut acc = Complex32::new(0.0, 0.0);
        for k in -760i32..760 {
            let (a, b) = (k + s, k + 1 + s);
            if a.abs() > 768 || b.abs() > 768 || k == 0 || k + 1 == 0 {
                continue;
            }
            let rx = prs_rx[(a + 768) as usize] * prs_rx[(b + 768) as usize].conj();
            let rf = prs_ref[(k + 768) as usize] * prs_ref[(k + 1 + 768) as usize].conj();
            acc += rx * rf.conj();
        }
        acc.norm()
    };
    (-12..=12).max_by(|&a, &b| score(a).total_cmp(&score(b))).unwrap_or(0)
}

/// Ensemble and stations in a capture at 2.048 MS/s, the ensemble `offset_hz` from the centre. None when there is
/// not a single null symbol (not DAB: a 1 ms OFDM-looking interference, for one, has none).
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    if (fs - FS).abs() > 1.0 {
        return None;
    }
    let mut x = iq.to_vec();
    if offset_hz != 0.0 {
        Mixer::new(offset_hz, fs).process(&mut x);
    }
    let (nulls, null_db) = null_starts(&x);
    if nulls.is_empty() {
        return None;
    }
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(N);
    let prs_ref: Vec<Complex32> = (-768..=768).map(prs).collect();
    let inter = interleaving();
    let keep = fic_puncturing();
    let scramble = prbs(768);
    let mut fic = Fic::default();
    let (mut fibs, mut fibs_ok) = (0u32, 0u32);
    let mut offset_hz_total = 0.0;
    let mut points = Vec::new();
    let mut seen = Vec::new();
    for &f in &nulls {
        let (dt, frac) = fine_timing(&x, f);
        let start = (f as isize + dt).max(0) as usize;
        if start + NNULL + 5 * NS > x.len() {
            continue;
        }
        // this frame's symbols 1..=4, the fractional offset taken out
        let raw = &x[start + NNULL..start + NNULL + 4 * NS];
        let mut seg = raw.to_vec();
        Mixer::new(frac, FS).process(&mut seg);
        let shift = integer_offset(&carriers(&seg, 0, fft.as_ref()), &prs_ref);
        // whole carriers come off in time too: a symbol with its prefix is 1.246 periods of 1 kHz, so each one
        // would otherwise turn the next symbol's phases by a quarter turn or so
        offset_hz_total = frac + shift as f64 * 1000.0;
        seen.push((((f - nulls[0]) as f64 / FRAME as f64).round() as usize, start, offset_hz_total));
        let mut seg = raw.to_vec();
        Mixer::new(offset_hz_total, FS).process(&mut seg);
        let sym: Vec<Vec<Complex32>> = (0..4).map(|l| carriers(&seg, l * NS, fft.as_ref())).collect();
        let at = |l: usize, k: i32| -> Complex32 { sym[l][(k + 768) as usize] };
        // soft bits of symbols 2, 3, 4: bit n is the real part of QPSK symbol n, bit n + K its imaginary part
        let mut soft = Vec::with_capacity(3 * 2 * K);
        // each carrier's level over the four symbols, for the picture
        let level: Vec<f32> = inter.iter().map(|&k| (0..4).map(|l| at(l, k).norm_sqr()).sum::<f32>() / 4.0).collect();
        for l in 1..4 {
            let d: Vec<Complex32> = inter.iter().map(|&k| at(l, k) * at(l - 1, k).conj()).collect();
            // what is left of the carrier offset turns the whole symbol: its fourth power points the other way
            let turn = -d.iter().zip(&level).map(|(v, &p)| (v / p.max(1e-12)).powu(4)).sum::<Complex32>();
            let back = Complex32::from_polar(1.0, -turn.arg() / 4.0);
            // each with its carrier, 0 the lowest (k = -768)
            let p: Vec<(Complex32, u32)> = d.iter().zip(&level).zip(&inter).map(|((v, &p), &k)| (v * back / p.max(1e-12), (k + 768) as u32)).collect();
            crate::constellation::keep(&mut points, &p, 20_000);
            let scale = d.iter().map(|v| v.norm()).sum::<f32>() / K as f32;
            let s = 1.0 / scale.max(1e-12);
            soft.extend(d.iter().map(|v| (v.re * s).clamp(-2.0, 2.0)));
            soft.extend(d.iter().map(|v| (v.im * s).clamp(-2.0, 2.0)));
        }
        for cw in soft.chunks_exact(FIC_BITS) {
            let (n, ok) = fic.codeword(cw, &keep, &scramble);
            fibs += n;
            fibs_ok += ok;
        }
    }
    let services = fic.service_list();
    let (ensemble, ensemble_short) = fic.ensemble.map_or((None, None), |(l, s)| (Some(l), s));
    Some(Report {
        frames: nulls.len() as u32,
        fibs,
        fibs_ok,
        null_db,
        freq_offset_hz: offset_hz_total,
        ensemble_id: fic.ensemble_id.map(|e| format!("{e:04X}")),
        ensemble,
        ensemble_short,
        services,
        ews: fic.warnings.ews,
        warnings: fic.warnings.list(),
        seconds: (iq.len() as f64 / fs) as f32,
        tii: tii(&x, &seen, fft.as_ref()),
        constellation: crate::constellation::measure_carriers("dqpsk", &points, 1537, 1000.0, &crate::constellation::phases(4, std::f32::consts::FRAC_PI_4)),
    })
}

// ---------- TII (14.8) ----------

/// Pattern `p` of table 26: which of a comb's eight carrier pairs are on, pair 0 in the top bit. The table's rows
/// are the 8-bit numbers with four ones, in rising order.
fn tii_pattern(p: u8) -> Option<u8> {
    (0u16..256).filter(|v| v.count_ones() == 4).nth(p as usize).map(|v| v as u8)
}

/// The first carrier of pair `b` of comb `c` in each quarter of the band (14.8.1, mode I); the pair is that carrier
/// and the next one up.
fn tii_carriers(c: usize, b: usize) -> [i32; 4] {
    let o = 2 * c as i32 + 48 * b as i32;
    [-768 + o, -384 + o, 1 + o, 385 + o]
}

/// Transmitters in the null symbols, strongest first. `frames`: each frame's number, where its null symbol starts
/// and the carrier offset measured in it. A transmitter fills the null symbol of every other frame with four of the
/// eight carrier pairs of its comb (its SubId), the four its pattern (its MainId) names, repeated in each quarter of
/// the band; both carriers of a pair carry the phase reference's phase of the lower one. One carrier of a pair
/// times the other's conjugate leaves only the channel between them, the same for all pairs of one transmitter, so
/// it adds up over the four quarters and the frames, and noise does not.
fn tii(x: &[Complex32], frames: &[(usize, usize, f64)], fft: &dyn rustfft::Fft<f32>) -> Vec<Tii> {
    let zero = Complex32::new(0.0, 0.0);
    let mut acc = [[[zero; 8]; 24]; 2];
    for &(m, start, offset) in frames {
        // the null symbol's last N samples less half a prefix: echoes of the frame's last symbol end before, the
        // next symbol's later paths start after
        let at = start + NNULL - N - NG / 2;
        if at + N > x.len() {
            continue;
        }
        let mut buf = x[at..at + N].to_vec();
        Mixer::new(offset, FS).process(&mut buf);
        fft.process(&mut buf);
        let bin = |k: i32| buf[((k + N as i32) % N as i32) as usize];
        for (c, comb) in acc[m % 2].iter_mut().enumerate() {
            for (b, a) in comb.iter_mut().enumerate() {
                *a += tii_carriers(c, b).iter().map(|&k| bin(k) * bin(k + 1).conj()).sum::<Complex32>();
            }
        }
    }
    // the frames with TII: the parity whose strongest pair stands out more from the rest
    let levels = |p: usize| -> (Vec<[f32; 8]>, f32) {
        let s: Vec<[f32; 8]> = acc[p].iter().map(|comb| comb.map(|a| a.norm())).collect();
        let mut all: Vec<f32> = s.iter().flatten().copied().collect();
        (s, median(&mut all))
    };
    let contrast = |(s, floor): &(Vec<[f32; 8]>, f32)| s.iter().flatten().fold(0f32, |m, &v| m.max(v)) / floor.max(1e-30);
    let (a, b) = (levels(0), levels(1));
    let (s, floor) = if contrast(&a) >= contrast(&b) { a } else { b };
    if floor <= 0.0 {
        return Vec::new();
    }
    let mut found: Vec<(u8, u8, f32)> = Vec::new();
    for (c, pairs) in s.iter().enumerate() {
        let mut order: Vec<usize> = (0..8).collect();
        order.sort_by(|&i, &j| pairs[j].total_cmp(&pairs[i]));
        // four pairs well above the noise, and clearly above the other four (two patterns on one comb would
        // light more than four)
        if pairs[order[3]] < 4.0 * floor || pairs[order[3]] < 2.0 * pairs[order[4]] {
            continue;
        }
        let bits = order[..4].iter().fold(0u8, |v, &b| v | 0x80 >> b);
        let Some(main) = (0..70u8).find(|&p| tii_pattern(p) == Some(bits)) else { continue };
        found.push((main, c as u8, order[..4].iter().map(|&b| pairs[b]).sum::<f32>()));
    }
    found.sort_by(|a, b| b.2.total_cmp(&a.2));
    let top = found.first().map_or(1.0, |f| f.2);
    found.into_iter().map(|(main, sub, p)| Tii { main, sub, db: 10.0 * (p / top).log10() }).collect()
}

/// The TII signal of transmitter `main`, `sub` over one null symbol, at the level the main signal's carriers have.
pub(crate) fn tii_symbol(main: u8, sub: u8) -> Vec<Complex32> {
    let bits = tii_pattern(main).expect("a pattern number below 70");
    let mut buf = vec![Complex32::new(0.0, 0.0); N];
    let bin = |k: i32| ((k + N as i32) % N as i32) as usize;
    for b in (0..8).filter(|b| bits & 0x80 >> b != 0) {
        for k in tii_carriers(sub as usize, b) {
            buf[bin(k)] += prs(k);
            buf[bin(k + 1)] += prs(k);
        }
    }
    rustfft::FftPlanner::<f32>::new().plan_fft_inverse(N).process(&mut buf);
    // its phase reference is the start of the null symbol's last N samples
    let scale = 1.0 / (K as f32).sqrt();
    (0..NNULL).map(|n| buf[(n + 2 * N - NNULL) % N] * scale).collect()
}

// ---------- transmitter (tests and the demo) ----------

#[derive(Clone, Debug)]
pub struct SynthService {
    pub sid: u16,
    pub label: &'static str,
    pub subchannel: u8,
    pub dab_plus: bool,
    pub bitrate_kbps: u32,
    pub protection: Protection,
}

/// EEP-3A, the usual protection.
pub const EEP_3A: Protection = Protection::Eep { b: false, level: 2 };

#[derive(Clone, Debug)]
pub struct SynthEnsemble {
    pub eid: u16,
    pub label: &'static str,
    pub services: Vec<SynthService>,
    /// Transmitters sending TII: MainId, SubId, amplitude against the main signal and delay in samples.
    pub tii: Vec<(u8, u8, f32, usize)>,
    /// Other FIGs it sends, whole.
    pub more: Vec<Vec<u8>>,
}

/// Text in EBU Latin, padded to 16 characters.
pub(crate) fn ebu_bytes(s: &str) -> [u8; 16] {
    let mut out = [b' '; 16];
    for (i, c) in s.chars().take(16).enumerate() {
        out[i] = EBU_LATIN.iter().position(|&e| e == c && c != '\0').unwrap_or(b'?' as usize) as u8;
    }
    out
}

/// The FIGs of an ensemble, each a complete FIG (header included).
pub(crate) fn figs(e: &SynthEnsemble) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    // FIG 0/0: EId, change flags, alarm, CIF count (zeros will do)
    out.push(vec![0x05, 0x00, (e.eid >> 8) as u8, e.eid as u8, 0, 0]);
    // FIG 0/1: start address and size; the long form for EEP, the short one (table 8 index) for UEP
    for sub in crate::dab_audio::layout(e) {
        let (id, start) = (sub.id << 2 | (sub.start >> 8) as u8, sub.start as u8);
        out.push(match sub.protection {
            Protection::Eep { b, level } => {
                vec![0x05, 0x01, id, start, 0x80 | (b as u8) << 4 | level << 2 | (sub.size >> 8) as u8, sub.size as u8]
            }
            Protection::Uep { index } => vec![0x05, 0x01, id, start, index & 0x3F],
        });
    }
    // FIG 0/2: one audio component per service, primary
    for s in &e.services {
        let asc = if s.dab_plus { 63 } else { 0 };
        out.push(vec![0x05, 0x02, (s.sid >> 8) as u8, s.sid as u8, 1, asc, s.subchannel << 2 | 0b10]);
    }
    let label = |ext: u8, id: u16, text: &str| {
        let mut f = vec![0x20 | 21, ext, (id >> 8) as u8, id as u8];
        f.extend(ebu_bytes(text));
        let n = text.chars().count().min(8);
        let flags: u16 = if n == 0 { 0 } else { !0u16 << (16 - n) };
        f.extend(flags.to_be_bytes());
        f
    };
    out.push(label(0x00, e.eid, e.label));
    for s in &e.services {
        out.push(label(0x01, s.sid, s.label));
    }
    out.extend(e.more.iter().cloned());
    // FIG lengths in headers: fix them from the content
    for f in &mut out {
        let len = (f.len() - 1) as u8;
        f[0] = (f[0] & 0xE0) | len;
    }
    out
}

/// FIBs (32 bytes each, CRC included) carrying the FIGs in turn, starting at FIG `from`.
pub(crate) fn fibs(figs: &[Vec<u8>], count: usize, from: usize) -> Vec<[u8; 32]> {
    let mut out = Vec::with_capacity(count);
    let mut next = from;
    for _ in 0..count {
        let mut data = Vec::with_capacity(30);
        loop {
            let f = &figs[next % figs.len()];
            if data.len() + f.len() > 30 {
                break;
            }
            data.extend_from_slice(f);
            next += 1;
        }
        if data.len() < 30 {
            data.push(0xFF);
        }
        data.resize(30, 0);
        let crc = fib_crc(&data);
        let mut fib = [0u8; 32];
        fib[..30].copy_from_slice(&data);
        fib[30..].copy_from_slice(&crc.to_be_bytes());
        out.push(fib);
    }
    out
}

/// One FIC codeword (2304 bits) from three FIBs.
pub(crate) fn fic_codeword(fibs3: &[[u8; 32]], keep: &[bool], scramble: &[u8]) -> Vec<u8> {
    let bits: Vec<u8> = fibs3.iter().flat_map(|f| f.iter().flat_map(|&b| (0..8).rev().map(move |i| b >> i & 1))).collect();
    let bits: Vec<u8> = bits.iter().zip(scramble).map(|(a, b)| a ^ b).collect();
    let mut s = 0usize;
    let mut mother = Vec::with_capacity(3096);
    for t in 0..774 {
        let a = if t < 768 { bits[t] as usize } else { 0 };
        mother.extend(encode_step(s, a));
        s = ((s << 1) | a) & 63;
    }
    mother.iter().zip(keep).filter(|&(_, &k)| k).map(|(&b, _)| b).collect()
}

/// An ensemble at 2.048 MS/s: `frames` transmission frames, the FIC carrying its FIGs, the sub-channels random.
pub fn modulate(e: &SynthEnsemble, frames: usize, seed: u64) -> Vec<Complex32> {
    let mut tx = crate::dab_audio::Transmitter::random(e, seed);
    (0..frames).flat_map(|_| tx.frame()).collect()
}

/// The demo's ensemble.
pub fn demo_ensemble() -> SynthEnsemble {
    let svc = |sid, label, subchannel, bitrate_kbps| SynthService { sid, label, subchannel, dab_plus: true, bitrate_kbps, protection: EEP_3A };
    SynthEnsemble {
        eid: 0x3201,
        label: "Mux Próba demo",
        services: vec![
            svc(0x3211, "Radio Łąka", 1, 64),
            svc(0x3212, "Jazz Żółw", 2, 48),
            svc(0x3213, "Wiadomości 24", 3, 72),
            SynthService { sid: 0x3214, label: "Klasyka MP2", subchannel: 4, dab_plus: false, bitrate_kbps: 96, protection: EEP_3A },
        ],
        tii: vec![(12, 3, 1.0, 0), (12, 7, 0.6, 140)],
        // it takes part in the EWS, and has nothing to warn of
        more: vec![fig15(false, false, &[], &[])],
    }
}

/// The demo's second ensemble, on another block.
pub fn demo_second() -> SynthEnsemble {
    let svc = |sid, label, subchannel| SynthService { sid, label, subchannel, dab_plus: true, bitrate_kbps: 56, protection: EEP_3A };
    SynthEnsemble {
        eid: 0x3102,
        label: "Mux lokalny",
        services: vec![svc(0x3121, "Radio Gość", 1), svc(0x3122, "Ruch Drogowy", 2)],
        tii: vec![(40, 1, 1.0, 0)],
        // a test on "Ruch Drogowy"
        more: vec![fig15(true, false, &[0x40 | 2], &[0x80 | 0x70])],
    }
}

/// cs8 at 2.048 MS/s: the ensemble `offset_hz` from the centre, `freq_err_hz` off on top, with noise, starting
/// `t0` seconds into a frame.
pub fn synth_capture(e: &SynthEnsemble, offset_hz: f64, freq_err_hz: f64, t0: f64, seconds: f64, seed: u64) -> Vec<u8> {
    let n = (FS * seconds) as usize;
    let skip = ((t0 * FS) as usize) % FRAME;
    let frames = (n + skip) / FRAME + 2;
    let mut x = modulate(e, frames, seed);
    // TII in the frames of CIFs 0 to 3 modulo 8: the even ones, counting from the first
    for &(main, sub, gain, delay) in &e.tii {
        let sym = tii_symbol(main, sub);
        for m in (0..frames).step_by(2) {
            for (v, s) in x[m * FRAME + delay..].iter_mut().zip(&sym) {
                *v += s * gain;
            }
        }
    }
    let step = 2.0 * std::f64::consts::PI * (offset_hz + freq_err_hz) / FS;
    let mut st = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut u = || {
        st ^= st << 13;
        st ^= st >> 7;
        st ^= st << 17;
        (st >> 11) as f32 / (1u64 << 53) as f32 - 0.5
    };
    let mut out = Vec::with_capacity(2 * n);
    for i in 0..n {
        let v = x[i + skip] * Complex32::from_polar(0.25, (step * i as f64) as f32) + Complex32::new(u(), u()) * 0.04;
        out.push((v.re * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
        out.push((v.im * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;

    #[test]
    fn prbs_starts_as_in_table_12() {
        let b: String = prbs(16).iter().map(|&b| (b'0' + b) as char).collect();
        assert_eq!(b, "0000011110111110");
    }

    #[test]
    fn fib_crc_matches_crc16_genibus() {
        // CRC-16 with x^16 + x^12 + x^5 + 1, from ones, complemented: the catalogue's GENIBUS
        assert_eq!(fib_crc(b"123456789"), 0xD64E);
    }

    #[test]
    fn interleaving_is_a_permutation_of_the_carriers() {
        let f = interleaving();
        assert_eq!(f.len(), K);
        let mut s = f.clone();
        s.sort();
        s.dedup();
        assert_eq!(s.len(), K);
        assert!(!f.contains(&0) && f.iter().all(|k| k.abs() <= 768));
        // the standard's table 25: n = 0..7 → k
        assert_eq!(&f[..8], &[-513, -14, 329, 692, -733, 13, 680, 273]);
    }

    #[test]
    fn puncturing_leaves_2304_bits() {
        assert_eq!(fic_puncturing().iter().filter(|&&k| k).count(), FIC_BITS);
    }

    #[test]
    fn viterbi_undoes_the_encoder() {
        let keep = fic_puncturing();
        let scramble = vec![0u8; 768];
        let fibs3 = [[0xA5u8; 32], [0x3Cu8; 32], [0x00u8; 32]];
        let cw = fic_codeword(&fibs3, &keep, &scramble);
        let mut soft = vec![0f32; keep.len()];
        let mut it = cw.iter();
        for (m, &k) in soft.iter_mut().zip(&keep) {
            if k {
                *m = 1.0 - 2.0 * *it.next().unwrap() as f32;
            }
        }
        // a few errors on the way
        for i in [10, 400, 1500, 2900] {
            soft[i] = -soft[i];
        }
        let bits = viterbi(&soft, 768);
        let want: Vec<u8> = fibs3.iter().flat_map(|f| f.iter().flat_map(|&b| (0..8).rev().map(move |i| b >> i & 1))).collect();
        assert_eq!(bits, want);
    }

    #[test]
    fn ebu_latin_has_polish_letters_where_the_table_puts_them() {
        assert_eq!(EBU_LATIN[0x24], 'ł');
        assert_eq!(EBU_LATIN[0x5E], 'Ł');
        assert_eq!(EBU_LATIN[0x60], 'Ą');
        assert_eq!(EBU_LATIN[0x1E], 'ż');
        assert_eq!(EBU_LATIN[0xFC], 'ś');
        assert_eq!(EBU_LATIN[0xFF], 'ħ');
        assert_eq!(EBU_LATIN[0x41], 'A');
    }

    #[test]
    fn finds_a_warning_and_that_there_is_none() {
        let read = |e: &SynthEnsemble, seconds| report(&cs8_to_complex(&synth_capture(e, 0.0, 1_200.0, 0.05, seconds, 9)), FS, 0.0).expect("frames");
        let calm = read(&demo_ensemble(), 1.0);
        assert!(calm.ews && calm.warnings.is_empty(), "{:?}", calm.warnings);
        let test = read(&demo_second(), 1.0);
        assert_eq!((test.warnings.len(), test.warnings[0].stage, test.warnings[0].subchannel), (1, Some("test"), Some(2)));
        // two parts of an area, one of them in 16ths
        let area = [fig15(true, false, &[0x43], &[0x01, 0x40 | 0x0A, 0x0B]), fig15(false, false, &[0x43], &[0x81, 0x0A, 0x8A, 0x81, 0x01])];
        let r = read(&SynthEnsemble { more: area.to_vec(), ..demo_ensemble() }, 1.0);
        assert_eq!((r.warnings.len(), r.warnings[0].stage, r.warnings[0].areas.len(), r.warnings[0].complete), (1, Some("start"), 4, true));
        // an ensemble from before
        let none = read(&SynthEnsemble { more: Vec::new(), ..demo_ensemble() }, 0.5);
        assert!(!none.ews && none.warnings.is_empty());
    }

    #[test]
    fn decodes_its_own_ensemble() {
        let e = demo_ensemble();
        let x = cs8_to_complex(&synth_capture(&e, 0.0, 3_300.0, 0.03, 1.0, 1));
        let r = report(&x, FS, 0.0).expect("frames");
        assert!(r.frames >= 9, "{r:?}");
        assert!(r.fibs_ok * 10 >= r.fibs * 9, "{r:?}");
        assert!((r.freq_offset_hz - 3_300.0).abs() < 50.0, "{}", r.freq_offset_hz);
        assert_eq!(r.ensemble.as_deref(), Some("Mux Próba demo"));
        assert_eq!(r.ensemble_id.as_deref(), Some("3201"));
        let lapka = r.services.iter().find(|s| s.sid == "3211").unwrap();
        assert_eq!(lapka.label.as_deref(), Some("Radio Łąka"));
        assert_eq!(lapka.short.as_deref(), Some("Radio Łą"));
        assert_eq!(lapka.kind.as_deref(), Some("dab+"));
        assert_eq!(lapka.bitrate_kbps, Some(64));
        let mp2 = r.services.iter().find(|s| s.sid == "3214").unwrap();
        assert_eq!(mp2.kind.as_deref(), Some("dab"));
        assert_eq!(r.services.len(), 4);
        // the changes of phase, and more noise on top
        let c = r.constellation.expect("constellation");
        assert_eq!((c.modulation, c.ideal.len()), ("dqpsk", 8));
        // the channel is flat: each group of carriers near the whole
        let m = c.carriers.as_ref().expect("carriers");
        assert_eq!((m.per_group, m.mer_db.len()), (17, 91));
        assert!(m.mer_db.iter().all(|v| v.is_some_and(|v| (v - c.mer_db).abs() < 2.5)), "{} {:?}", c.mer_db, m.mer_db);
        let mut g = crate::voice::Lcg(3);
        let noisy: Vec<Complex32> = x.iter().map(|v| v + Complex32::new(g.next(), g.next()) * 0.25).collect();
        let n = report(&noisy, FS, 0.0).and_then(|r| r.constellation).expect("constellation in noise");
        assert!(c.mer_db > 18.0 && n.mer_db < c.mer_db - 8.0, "{} {}", c.mer_db, n.mer_db);
    }

    #[test]
    fn tii_patterns_and_carriers_follow_the_standard() {
        // table 26, a few rows, pair 0 the leftmost digit
        assert_eq!([0, 11, 34, 69].map(|p| tii_pattern(p).unwrap()), [0b0000_1111, 0b0011_0110, 0b0111_1000, 0b1111_0000]);
        assert_eq!(tii_pattern(70), None);
        // figure 64: comb 1, pattern 11 lights pairs 2, 3, 5 and 6
        let firsts: Vec<i32> = [2, 3, 5, 6].iter().flat_map(|&b| tii_carriers(1, b)).collect();
        let mut firsts = firsts;
        firsts.sort();
        assert_eq!(firsts, [-670, -622, -526, -478, -286, -238, -142, -94, 99, 147, 243, 291, 483, 531, 627, 675]);
        // a symbol of it has exactly those 32 carriers, each pair with one phase
        let sym = tii_symbol(11, 1);
        let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(N);
        let mut buf = sym[NNULL - N..].to_vec();
        fft.process(&mut buf);
        let on: Vec<i32> = (-768..=768).filter(|&k| buf[((k + N as i32) % N as i32) as usize].norm() > 1.0).collect();
        assert_eq!(on.len(), 32);
        for k in firsts {
            let (a, b) = (buf[((k + N as i32) % N as i32) as usize], buf[((k + 1 + N as i32) % N as i32) as usize]);
            assert!((a - b).norm() < 1e-3 * a.norm() && (a / a.norm() - prs(k)).norm() < 1e-3, "{k}");
        }
    }

    #[test]
    fn names_the_transmitters_by_their_tii() {
        let mut e = demo_second();
        e.tii = vec![(12, 3, 1.0, 0), (12, 17, 0.5, 120), (40, 8, 0.25, 60)];
        for (t0, noise) in [(0.03, 0.0), (0.07, 0.1)] {
            let mut g = crate::voice::Lcg(5);
            let x: Vec<Complex32> = cs8_to_complex(&synth_capture(&e, 0.0, 3_300.0, t0, 1.0, 2))
                .iter()
                .map(|v| v + Complex32::new(g.next(), g.next()) * noise)
                .collect();
            let r = report(&x, FS, 0.0).expect("frames");
            let ids: Vec<(u8, u8)> = r.tii.iter().map(|t| (t.main, t.sub)).collect();
            assert_eq!(ids, [(12, 3), (12, 17), (40, 8)], "{t0}: {:?}", r.tii);
            for (t, db) in r.tii.iter().zip([0.0, -6.0, -12.0]) {
                assert!((t.db - db).abs() < 1.5, "{t0}: {:?}", r.tii);
            }
        }
        // an ensemble without TII names none
        e.tii.clear();
        let r = report(&cs8_to_complex(&synth_capture(&e, 0.0, 3_300.0, 0.03, 1.0, 2)), FS, 0.0).expect("frames");
        assert!(r.tii.is_empty(), "{:?}", r.tii);
    }

    #[test]
    fn impulses_over_weak_noise_are_not_dab() {
        // as heard at home: background a few units, spikes a thousand times stronger every millisecond (USB
        // frames, say), one missing in each 96: the gap between two spikes is far below a mean that spikes make
        let mut st = 11u64;
        let mut u = || {
            st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (st >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        };
        let x: Vec<Complex32> = (0..(FS as usize))
            .map(|i| {
                let spike = if i % 2048 < 6 && (i / 2048) % 96 != 0 { 40.0 } else { 1.0 };
                Complex32::new(u(), u()) * 0.02 * spike
            })
            .collect();
        assert!(report(&x, FS, 0.0).is_none());
    }

    #[test]
    fn noise_and_steady_ofdm_without_nulls_are_not_dab() {
        let mut x = cs8_to_complex(&synth_capture(&demo_ensemble(), 0.0, 0.0, 0.0, 0.5, 2));
        // fill the null symbols with noise as loud as the signal: no dip, no DAB
        let p = x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len() as f32;
        let mut st = 5u64;
        for v in x.iter_mut() {
            if v.norm_sqr() < p * 0.1 {
                st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *v = Complex32::from_polar(p.sqrt(), (st >> 40) as f32 / (1u64 << 24) as f32 * 6.283);
            }
        }
        assert!(report(&x, FS, 0.0).is_none());
    }
}

