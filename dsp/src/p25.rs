//! P25 Phase 1 (TIA-102), the voice radio of emergency services and others in North America, Australia and elsewhere,
//! the open signalling only: the network access code, and from voice frames the talkgroup or the called radio, the
//! calling one, emergency, and whether the voice is encrypted. Voice (IMBE) is not decoded. A trunking control channel
//! is recognised with its NAC, but its messages are not read.
//!
//! C4FM: four-level FSK at 4800 symbols/s (±600 and ±1800 Hz), whose pulse is shaped so that a receiver averages the
//! frequency over one symbol. That average is the phase turned in the symbol, so linear simulcast sites, which send
//! the same turns as CQPSK, come through the same FM receiver. Each data unit has 48 bits of sync, the 64-bit NID
//! (NAC, the unit's kind, BCH(63,16) parity), then its content, with a status symbol after every 35. Voice comes in
//! units of 180 ms: LDU1 has the link control (24 hex words of six bits in Hamming(10,6), the second half of them
//! Reed–Solomon parity), LDU2 the encryption sync. A header unit (Golay(18,6)) also has the encryption, and a
//! terminator may repeat the link control (Golay(24,12)).
//!
//! The layout and the codes are the ones in MMDVMHost (P25NID.cpp, P25Data.cpp, P25Utils.cpp, RS634717.cpp), checked
//! with op25's p25p1_fdma.cc and dsd-fme's p25p1_*.c and p25_lcw.c. The code is our own.

use rustfft::num_complex::Complex32;

use crate::dmr::{bytes_of, symbol_of};
use crate::voice::{Air, Fit, Lcg, PULSE_SPS, SYMBOL_RATE, Sign, Track, bits_msb, golay24, hard, modulate, nearest, number};

pub const MODE: &str = "P25";
const SYNC: u64 = 0x5575_F5FF_77FF;
/// A status symbol follows each 35 others.
const STATUS_EVERY: usize = 36;
const SYNC_MATCH: f32 = 0.7;
/// The BCH code can mend 11 bits, but then noise passes for some NID too often. So many only when the NAC was heard
/// before, and this many otherwise.
const NID_ERRORS: u32 = 7;
const NID_ERRORS_KNOWN: u32 = 11;

/// The algorithm ID of voice in the clear.
const CLEAR: u8 = 0x80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Header,
    Terminator,
    /// Voice with the link control.
    Voice1,
    /// Trunking: a control channel, or signalling between calls.
    Signalling,
    /// Voice with the encryption sync.
    Voice2,
    Data,
    /// A terminator with the link control.
    TerminatorLc,
}

/// The kinds of unit: the ID in the NID, the NID's last bit (outside the BCH code) and the length in symbols.
const UNITS: [(Unit, u64, u64, usize); 7] = [
    (Unit::Header, 0x0, 0, 396),
    (Unit::Terminator, 0x3, 0, 72),
    (Unit::Voice1, 0x5, 1, 864),
    (Unit::Signalling, 0x7, 0, 57),
    (Unit::Voice2, 0xA, 1, 864),
    (Unit::Data, 0xC, 0, 57),
    (Unit::TerminatorLc, 0xF, 0, 216),
];
/// The sync and the NID, with the status symbol in them.
const NID_END: usize = 57;

/// Who talks to whom, from the link control of a voice call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lc {
    pub group: bool,
    pub target: u32,
    pub source: u32,
    pub emergency: bool,
    pub encrypted: bool,
}

impl Lc {
    /// Only the two formats that name the call on this channel: the group call and the call between two radios. Others
    /// describe other channels, or are a manufacturer's own.
    fn parse(b: &[u8]) -> Option<Lc> {
        let group = match (b[0], b[1]) {
            (0x00, 0 | 1) => true,
            (0x03, 0 | 1) => false,
            _ => return None,
        };
        let id = |b: &[u8]| b.iter().fold(0u32, |a, &v| (a << 8) | v as u32);
        Some(Lc {
            group,
            target: if group { id(&b[4..6]) } else { id(&b[3..6]) },
            source: id(&b[6..9]),
            emergency: b[2] & 0x80 != 0,
            encrypted: b[2] & 0x40 != 0,
        })
    }

    fn bytes(&self) -> Vec<u8> {
        let (t, s) = (self.target.to_be_bytes(), self.source.to_be_bytes());
        let options = (self.emergency as u8) << 7 | (self.encrypted as u8) << 6;
        vec![if self.group { 0 } else { 3 }, 0, options, if self.group { 0 } else { t[1] }, t[2], t[3], s[1], s[2], s[3]]
    }
}

#[derive(Clone, Debug)]
pub struct Frame {
    /// Seconds into the stream.
    pub t: f64,
    pub until: f64,
    pub nac: u16,
    pub unit: Unit,
    pub lc: Option<Lc>,
    /// From the last header or encryption sync of this transmission.
    pub algorithm: Option<u8>,
    /// Its symbols in levels (±1, ±3), for the picture.
    pub levels: Vec<f32>,
}

impl Frame {
    pub(crate) fn sign(&self) -> Sign {
        let id = |v: u32| (v != 0).then(|| v.to_string());
        Sign {
            mode: MODE,
            first_s: self.t,
            last_s: self.until,
            call: !matches!(self.unit, Unit::Signalling | Unit::Data),
            from: self.lc.and_then(|l| id(l.source)),
            to: self.lc.and_then(|l| id(l.target)),
            group: self.lc.map(|l| l.group),
            // the algorithm knows better than the option bit
            encrypted: self.algorithm.map(|a| a != CLEAR).or(self.lc.map(|l| l.encrypted)),
            emergency: self.lc.is_some_and(|l| l.emergency),
            end: matches!(self.unit, Unit::Terminator | Unit::TerminatorLc),
            ..Sign::default()
        }
    }
}

// ---------- coding ----------

/// NAC and unit ID with the parity of BCH(63,16) (generator 6331141367235453 octal), and the 64th bit left zero.
fn bch(data: u64) -> u64 {
    let mut r = data << 47;
    for i in (47..63).rev() {
        if (r >> i) & 1 == 1 {
            r ^= 0xCD93_0BDD_3B2B << (i - 47);
        }
    }
    ((data << 47) | r) << 1
}

/// Hamming(10,6,3): six bits, then the parity of four choices of them.
fn hamming(d: u32) -> u32 {
    let parity = [0b111001u32, 0b110101, 0b101110, 0b011110].iter().fold(0, |a, m| (a << 1) | ((d & m).count_ones() & 1));
    (d << 4) | parity
}

/// GF(64) with x⁶+x+1, and Reed–Solomon codes over it with the roots α, α²… Words start with the highest power.
struct Gf64 {
    exp: [u8; 63],
    log: [u8; 64],
}

impl Gf64 {
    fn new() -> Self {
        let (mut exp, mut log) = ([0u8; 63], [0u8; 64]);
        let mut x = 1u8;
        for (i, e) in exp.iter_mut().enumerate() {
            *e = x;
            log[x as usize] = i as u8;
            x = if x & 32 != 0 { (x << 1) ^ 0x43 } else { x << 1 };
        }
        Self { exp, log }
    }

    fn alpha(&self, e: i32) -> u8 {
        self.exp[e.rem_euclid(63) as usize]
    }

    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 { 0 } else { self.alpha(self.log[a as usize] as i32 + self.log[b as usize] as i32) }
    }

    fn div(&self, a: u8, b: u8) -> u8 {
        if a == 0 { 0 } else { self.alpha(self.log[a as usize] as i32 - self.log[b as usize] as i32) }
    }

    fn parity(&self, data: &[u8], n: usize) -> Vec<u8> {
        let mut g = vec![1u8];
        for j in 1..=n as i32 {
            g.push(0);
            for i in (1..g.len()).rev() {
                g[i] ^= self.mul(g[i - 1], self.alpha(j));
            }
        }
        let mut r = vec![0u8; n + 1];
        for &d in data {
            let f = d ^ r[0];
            for i in 0..n {
                r[i] = r[i + 1] ^ self.mul(f, g[i + 1]);
            }
        }
        r.truncate(n);
        r
    }

    /// p[0] + p[1]·x + p[2]·x²…
    fn eval(&self, p: &[u8], x: u8) -> u8 {
        p.iter().rev().fold(0, |a, &c| self.mul(a, x) ^ c)
    }

    fn syndromes(&self, word: &[u8], n: usize) -> Vec<u8> {
        (1..=n as i32).map(|j| word.iter().fold(0, |a, &c| self.mul(a, self.alpha(j)) ^ c)).collect()
    }

    /// Mends up to n/2 wrong symbols of a word with `n` of parity (Berlekamp–Massey, then Chien and Forney).
    fn correct(&self, word: &mut [u8], n: usize) -> bool {
        let syn = self.syndromes(word, n);
        if syn.iter().all(|&s| s == 0) {
            return true;
        }
        let (mut lambda, mut prev) = (vec![1u8], vec![1u8]);
        let (mut l, mut shift, mut last) = (0usize, 1usize, 1u8);
        for r in 0..n {
            let delta = lambda.iter().enumerate().take(r + 1).fold(0, |a, (i, &c)| a ^ self.mul(c, syn[r - i]));
            if delta == 0 {
                shift += 1;
                continue;
            }
            let f = self.div(delta, last);
            let old = lambda.clone();
            lambda.resize(lambda.len().max(prev.len() + shift), 0);
            for (i, &c) in prev.iter().enumerate() {
                lambda[i + shift] ^= self.mul(f, c);
            }
            if 2 * l <= r {
                (l, prev, last, shift) = (r + 1 - l, old, delta, 1);
            } else {
                shift += 1;
            }
        }
        if l > n / 2 {
            return false;
        }
        let mut omega = vec![0u8; n];
        for (i, &c) in lambda.iter().enumerate() {
            for (j, &s) in syn.iter().enumerate().take(n.saturating_sub(i)) {
                omega[i + j] ^= self.mul(c, s);
            }
        }
        let slope: Vec<u8> = lambda.iter().enumerate().skip(1).map(|(i, &c)| if i % 2 == 1 { c } else { 0 }).collect();
        let top = word.len() as i32 - 1;
        let mut found = 0;
        for (i, w) in word.iter_mut().enumerate() {
            let x = self.alpha(i as i32 - top);
            if self.eval(&lambda, x) == 0 {
                let d = self.eval(&slope, x);
                if d == 0 {
                    return false;
                }
                *w ^= self.div(self.eval(&omega, x), d);
                found += 1;
            }
        }
        found == l && self.syndromes(word, n).iter().all(|&s| s == 0)
    }
}

/// Six-bit symbols as bytes.
fn pack(hex: &[u8]) -> Vec<u8> {
    bytes_of(&hex.iter().flat_map(|&h| bits_msb(h as u64, 6)).collect::<Vec<u8>>())
}

fn unpack(bytes: &[u8]) -> Vec<u8> {
    let bits: Vec<u8> = bytes.iter().flat_map(|&b| bits_msb(b as u64, 8)).collect();
    bits.chunks(6).map(|c| number(c) as u8).collect()
}

// ---------- receiver ----------

/// The average over one symbol, whose length is no whole number of samples.
fn average(sps: f64) -> Vec<f32> {
    let half = (sps / 2.0 + 0.5).floor() as i64;
    (-half..=half)
        .map(|n| {
            let n = n as f64;
            (((n + 0.5).min(sps / 2.0) - (n - 0.5).max(-sps / 2.0)).max(0.0) / sps) as f32
        })
        .collect()
}

pub struct Decoder {
    track: Track,
    sync: Vec<f32>,
    from: f64,
    /// A unit whose NID was read and whose end has not come yet.
    waiting: Option<(f64, Fit, u16, usize)>,
    nids: Vec<u64>,
    gf: Gf64,
    known: Vec<u16>,
    algorithm: Option<u8>,
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        let sync = bits_msb(SYNC, 48).chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect();
        Self {
            track: Track::new(rate, average(rate / SYMBOL_RATE)),
            sync,
            from: 0.0,
            waiting: None,
            // the code is linear: the NID of a NAC and a unit is this one XOR the unit's
            nids: (0..4096).map(|nac| bch(nac << 4)).collect(),
            gf: Gf64::new(),
            known: Vec::new(),
            algorithm: None,
        }
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<Frame> {
        let mut out = Vec::new();
        for piece in audio.chunks(4096) {
            self.track.push(piece);
            loop {
                if let Some((at, fit, nac, kind)) = self.waiting {
                    let length = UNITS[kind].3;
                    if at > self.track.back(length as f64) {
                        break;
                    }
                    self.waiting = None;
                    out.push(self.read(at, &fit, nac, kind));
                    self.from = at + (length as f64 - 1.0) * self.track.sps;
                }
                let to = self.track.back(NID_END as f64);
                let Some((at, fit)) = self.track.hunt(self.from, to, &self.sync, SYNC_MATCH) else {
                    self.from = self.from.max(to);
                    break;
                };
                match self.read_nid(at, &fit) {
                    Some((nac, kind)) => self.waiting = Some((at, fit, nac, kind)),
                    None => self.from = at + self.track.sps / 2.0,
                }
            }
            self.track.forget(self.waiting.map_or(self.from, |w| w.0));
        }
        out
    }

    /// The unit's soft bits without the status symbols, from its start to `symbols` of it.
    fn bits(&self, at: f64, fit: &Fit, symbols: usize) -> Vec<f32> {
        let soft = self.track.soft_dibits(at, symbols, fit);
        soft.chunks(2 * STATUS_EVERY).flat_map(|c| c[..c.len().min(2 * STATUS_EVERY - 2)].to_vec()).collect()
    }

    /// The NAC and the kind of unit (its place in UNITS) whose NID is the nearest.
    fn read_nid(&mut self, at: f64, fit: &Fit) -> Option<(u16, usize)> {
        let got = hard(&self.bits(at, fit, NID_END)[48..112]);
        let (errors, nac, kind) = UNITS
            .iter()
            .enumerate()
            .flat_map(|(kind, &(_, id, last, _))| {
                let rest = got ^ bch(id) ^ last;
                self.nids.iter().enumerate().map(move |(nac, n)| ((n ^ rest).count_ones(), nac as u16, kind))
            })
            .min()?;
        // all zeros and all ones are words of the code too, and a carrier beside the channel's centre reads as one
        if matches!((nac, UNITS[kind].0), (0, Unit::Header) | (0xFFF, Unit::TerminatorLc)) {
            return None;
        }
        let known = self.known.contains(&nac);
        if errors > if known { NID_ERRORS_KNOWN } else { NID_ERRORS } {
            return None;
        }
        if !known {
            self.known.push(nac);
        }
        Some((nac, kind))
    }

    fn read(&mut self, at: f64, fit: &Fit, nac: u16, kind: usize) -> Frame {
        let (unit, _, _, length) = UNITS[kind];
        let bits = self.bits(at, fit, length);
        let body = &bits[112..];
        // the hex words of LDU1 and LDU2 lie in six groups of four between the voice frames
        let ldu = || -> Vec<u8> {
            (0..6).flat_map(|g| body[288 + 184 * g..][..40].chunks(10)).map(|w| nearest(w, (0..64).map(hamming)) as u8).collect()
        };
        let mut lc = None;
        match unit {
            Unit::Header => {
                let mut w: Vec<u8> = body[..36 * 18].chunks(18).map(|w| nearest(w, (0..64).map(golay24)) as u8).collect();
                self.algorithm = self.gf.correct(&mut w, 16).then(|| pack(&w[..20])[10]);
            }
            Unit::Voice1 => {
                let mut w = ldu();
                lc = self.gf.correct(&mut w, 12).then(|| Lc::parse(&pack(&w[..12]))).flatten();
            }
            Unit::Voice2 => {
                let mut w = ldu();
                if self.gf.correct(&mut w, 8) {
                    self.algorithm = Some(pack(&w[..16])[9]);
                }
            }
            Unit::TerminatorLc => {
                let words = body[..12 * 24].chunks(24).map(|w| nearest(w, (0..4096).map(golay24)));
                let mut w: Vec<u8> = words.flat_map(|d| [(d >> 6) as u8, (d & 63) as u8]).collect();
                lc = self.gf.correct(&mut w, 12).then(|| Lc::parse(&pack(&w[..12]))).flatten();
            }
            Unit::Terminator | Unit::Signalling | Unit::Data => {}
        }
        let end = at + length as f64 * self.track.sps;
        let levels = self.track.levels(at, length, &self.track.refine(at, length, fit));
        let f = Frame { t: self.track.seconds(at), until: self.track.seconds(end), nac, unit, lc, algorithm: self.algorithm, levels };
        if matches!(unit, Unit::Terminator | Unit::TerminatorLc) {
            self.algorithm = None;
        }
        f
    }
}

// ---------- synthesis (tests) ----------

/// The symbols of a unit with the given content, padded with zeros to `symbols` with the status symbols in.
fn unit_symbols(nac: u16, unit: Unit, content: &[u8], symbols: usize) -> Vec<f32> {
    let &(_, id, last, _) = UNITS.iter().find(|u| u.0 == unit).unwrap();
    let mut bits = bits_msb(SYNC, 48);
    bits.extend(bits_msb(bch((nac as u64) << 4 | id) | last, 64));
    bits.extend(content);
    let mut dibits: Vec<u8> = bits.chunks(2).map(|d| (d[0] << 1) | d[1]).collect();
    dibits.resize(symbols - symbols / STATUS_EVERY, 0);
    let with_status = dibits.chunks(STATUS_EVERY - 1).flat_map(|c| c.iter().copied().chain((c.len() == STATUS_EVERY - 1).then_some(0b10)));
    with_status.map(symbol_of).collect()
}

fn ldu_content(hex: &[u8], g: &mut Lcg) -> Vec<u8> {
    let mut bits: Vec<u8> = (0..1568).map(|_| g.bit()).collect();
    for (k, &h) in hex.iter().enumerate() {
        bits[288 + 184 * (k / 4) + 10 * (k % 4)..][..10].copy_from_slice(&bits_msb(hamming(h as u32) as u64, 10));
    }
    bits
}

/// A synthetic call: who, on which NAC and with which algorithm.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Talk {
    pub nac: u16,
    pub lc: Lc,
    pub algorithm: u8,
}

/// A header, `pairs` of voice units (360 ms each) and a terminator, as symbols.
fn transmission(talk: &Talk, pairs: usize, g: &mut Lcg) -> Vec<f32> {
    let gf = Gf64::new();
    let coded = |bytes: &[u8], parity: usize| {
        let mut hex = unpack(bytes);
        hex.extend(gf.parity(&hex, parity));
        hex
    };
    let mut es = vec![0x5Au8; 9];
    es.extend([talk.algorithm, 0, 1]);
    let mut header = vec![0x5Au8; 9];
    header.extend([0, talk.algorithm, 0, 1, 0, 0]);
    let lc = coded(&talk.lc.bytes(), 12);
    // something before the first sync, as a radio's carrier has
    let mut symbols: Vec<f32> = (0..20).map(|_| symbol_of(g.bit() << 1 | g.bit())).collect();
    let words: Vec<u8> = coded(&header, 16).iter().flat_map(|&h| bits_msb(golay24(h as u32) as u64, 18)).collect();
    symbols.extend(unit_symbols(talk.nac, Unit::Header, &words, 396));
    for _ in 0..pairs {
        symbols.extend(unit_symbols(talk.nac, Unit::Voice1, &ldu_content(&lc, g), 864));
        symbols.extend(unit_symbols(talk.nac, Unit::Voice2, &ldu_content(&coded(&es, 8), g), 864));
    }
    let words: Vec<u8> = lc.chunks(2).flat_map(|h| bits_msb(golay24((h[0] as u32) << 6 | h[1] as u32) as u64, 24)).collect();
    symbols.extend(unit_symbols(talk.nac, Unit::TerminatorLc, &words, 216));
    symbols.extend([1.0; 4]);
    symbols
}

/// C4FM's pulse: a raised cosine (α 0.2) with the inverse of what averaging over a symbol does to it.
fn pulse() -> Vec<f32> {
    let half = 4 * PULSE_SPS as i64;
    let h: Vec<f64> = (-half..=half)
        .map(|n| {
            let t = n as f64 / PULSE_SPS as f64;
            // the spectrum up to (1 + α)/2 of the symbol rate, summed
            (0..240)
                .map(|k| {
                    let f = (k as f64 + 0.5) * 0.6 / 240.0;
                    let cosine = if f < 0.4 { 1.0 } else { 0.5 + 0.5 * (std::f64::consts::PI * (f - 0.4) / 0.2).cos() };
                    let x = std::f64::consts::PI * f;
                    cosine * x / x.sin() * (2.0 * std::f64::consts::PI * f * t).cos()
                })
                .sum()
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter().map(|v| (v / sum) as f32).collect()
}

pub(crate) fn synth(talk: &Talk, pairs: usize, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    modulate(&transmission(talk, pairs, g), &pulse(), 600.0, air, g)
}

pub(crate) const DEMO: Talk =
    Talk { nac: 0xABC, lc: Lc { group: true, target: 101, source: 1_234_567, emergency: false, encrypted: false }, algorithm: CLEAR };

/// A group call in the clear, on air from 0.15 s until just before the end.
pub fn synth_capture(seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let air = Air { seconds, fs, offset_hz, noise, drift_ppm: 0.0, start_s: 0.15 };
    let pairs = ((seconds - air.start_s - 0.2) / 0.36).max(1.0) as usize;
    synth(&DEMO, pairs, &air, &mut Lcg(seed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dmr::rrc;
    use crate::voice::report;

    const FS: f64 = 240_000.0;

    #[test]
    fn codes_match_the_published_ones() {
        let gf = Gf64::new();
        let row = |k: usize, i: usize, n: usize| gf.parity(&(0..k).map(|j| (i == j) as u8).collect::<Vec<_>>(), n);
        // the first two rows of the matrices in RS634717.cpp
        assert_eq!(row(12, 0, 12), [0o62, 0o44, 0o3, 0o25, 0o14, 0o16, 0o27, 0o3, 0o53, 0o4, 0o36, 0o47]);
        assert_eq!(row(12, 1, 12), [0o11, 0o12, 0o11, 0o11, 0o16, 0o64, 0o67, 0o55, 0o1, 0o76, 0o26, 0o73]);
        assert_eq!(row(16, 0, 8), [0o51, 0o45, 0o67, 0o15, 0o64, 0o67, 0o52, 0o12]);
        let header = [0o74, 0o37, 0o34, 0o6, 0o2, 0o7, 0o44, 0o64, 0o26, 0o14, 0o26, 0o44, 0o54, 0o13, 0o77, 0o5];
        assert_eq!(row(20, 0, 16), header);
        // the first row of the NID's matrix is its generator, turned by one
        assert_eq!(bch(0x8000), 0x8000_CD93_0BDD_3B2A);
        assert!((0..64).all(|a| (0..a).all(|b| (hamming(a) ^ hamming(b)).count_ones() >= 3)));
        // the lengths come out as in P25Defines.h
        assert_eq!(unit_symbols(1, Unit::Voice1, &[0; 1568], 864).len(), 864);
        assert_eq!(unit_symbols(1, Unit::Terminator, &[], 72).len(), 72);
    }

    #[test]
    fn reed_solomon_mends_half_its_parity() {
        let gf = Gf64::new();
        let mut g = Lcg(3);
        for (k, n) in [(12, 12), (16, 8), (20, 16)] {
            let mut word: Vec<u8> = (0..k).map(|_| ((g.next() + 0.5) * 64.0) as u8).collect();
            word.extend(gf.parity(&word, n));
            for errors in 1..=n / 2 {
                let mut bad = word.clone();
                for e in 0..errors {
                    bad[(e * 5 + 2) % (k + n)] ^= 1 + (e as u8 * 7) % 63;
                }
                assert!(gf.correct(&mut bad, n) && bad == word, "{errors} errors of RS({}, {k})", k + n);
            }
        }
    }

    #[test]
    fn a_group_call() {
        for (noise, tuned, drift_ppm) in [(0.02, 0.0, 0.0), (0.3, 1000.0, 40.0), (0.3, -1000.0, -40.0)] {
            let air = Air { seconds: 1.6, fs: FS, offset_hz: 30e3, noise, drift_ppm, start_s: 0.2 };
            let x = synth(&DEMO, 3, &air, &mut Lcg(5));
            let s = report(&x, FS, 30e3 + tuned).expect("units");
            assert_eq!((s.modes.as_slice(), s.nacs.as_slice(), s.frames), (["P25"].as_slice(), [0xABC].as_slice(), 8), "{s:?}");
            assert_eq!(s.calls.len(), 1, "{s:?}");
            let c = &s.calls[0];
            assert_eq!((c.from.as_deref(), c.to.as_deref(), c.group), (Some("1234567"), Some("101"), Some(true)));
            assert!(c.ended && c.encrypted == Some(false) && !c.emergency && c.via.is_empty(), "{c:?}");
            assert!((c.last_s - c.first_s - 1.2075).abs() < 0.02, "{c:?}");
        }
    }

    #[test]
    fn an_encrypted_emergency_between_two_radios_joined_halfway() {
        let lc = Lc { group: false, target: 7_654_321, source: 1_234_567, emergency: true, encrypted: true };
        let air = Air { seconds: 1.7, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 20.0, start_s: 0.0 };
        // upside down as well
        let x: Vec<Complex32> = synth(&Talk { nac: 0x123, lc, algorithm: 0x84 }, 4, &air, &mut Lcg(6)).iter().map(|v| v.conj()).collect();
        let s = report(&x[(0.3 * FS) as usize..], FS, -30e3).expect("units");
        assert_eq!((s.calls.len(), s.nacs.as_slice()), (1, [0x123].as_slice()), "{s:?}");
        let c = &s.calls[0];
        assert_eq!((c.from.as_deref(), c.to.as_deref(), c.group), (Some("1234567"), Some("7654321"), Some(false)));
        assert!(c.ended && c.encrypted == Some(true) && c.emergency);
    }

    #[test]
    fn a_carrier_beside_the_centre_has_no_nid() {
        // it jumps like a sync, then stays: at +1 the bits are all zeros, at −3 and beyond all ones
        let sync: Vec<f32> = bits_msb(SYNC, 48).chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect();
        for level in [1.0, -4.0] {
            let mut symbols = vec![level; 40];
            for _ in 0..5 {
                symbols.extend(&sync);
                symbols.extend([level; 200]);
            }
            let air = Air { seconds: 0.6, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 0.0, start_s: 0.0 };
            let x = modulate(&symbols, &pulse(), 600.0, &air, &mut Lcg(4));
            assert!(report(&x, FS, 30e3).is_none(), "level {level}");
        }
    }

    #[test]
    fn a_control_channel_has_a_nac_and_no_calls() {
        let mut g = Lcg(8);
        let mut symbols = vec![1.0; 10];
        for _ in 0..12 {
            let block: Vec<u8> = (0..196).map(|_| g.bit()).collect();
            symbols.extend(unit_symbols(0x0F1, Unit::Signalling, &block, 180));
        }
        let air = Air { seconds: 0.8, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 0.0, start_s: 0.2 };
        let s = report(&modulate(&symbols, &pulse(), 600.0, &air, &mut g), FS, 30e3).expect("units");
        assert_eq!((s.modes.as_slice(), s.nacs.as_slice(), s.frames), (["P25"].as_slice(), [0x0F1].as_slice(), 12), "{s:?}");
        assert!(s.calls.is_empty());
    }

    #[test]
    fn a_simulcast_site_sending_cqpsk() {
        // the same symbols as turns of the phase (±45° and ±135°), the carrier through a raised cosine (α 0.2)
        let mut g = Lcg(9);
        let symbols = transmission(&DEMO, 3, &mut g);
        let h = rrc(PULSE_SPS as f64);
        let twice = |i: usize| (0..h.len()).filter_map(|j| Some(h[j] * h.get((i + h.len() / 2).checked_sub(j)?)?)).sum();
        let cosine: Vec<f32> = (0..h.len()).map(twice).collect();
        let mut base = vec![Complex32::new(0.0, 0.0); symbols.len() * PULSE_SPS + cosine.len()];
        let mut phase = 0f32;
        for (k, s) in symbols.iter().enumerate() {
            phase += s * std::f32::consts::FRAC_PI_4;
            for (j, c) in cosine.iter().enumerate() {
                base[k * PULSE_SPS + j] += Complex32::from_polar(0.3 * c * PULSE_SPS as f32, phase);
            }
        }
        for (noise, tuned) in [(0.05, 0.0), (0.2, 800.0)] {
            let x: Vec<Complex32> = (0..(1.6 * FS) as usize)
                .map(|i| {
                    let t = i as f64 / FS;
                    let v = base.get(((t - 0.2) * 48_000.0) as usize).copied().filter(|_| t >= 0.2).unwrap_or_default();
                    let turn = (2.0 * std::f64::consts::PI * (30e3 * t).fract()) as f32;
                    v * Complex32::from_polar(1.0, turn) + Complex32::new(noise * g.next(), noise * g.next())
                })
                .collect();
            let s = report(&x, FS, 30e3 + tuned).expect("units");
            assert!(s.calls.len() == 1 && s.calls[0].from.as_deref() == Some("1234567") && s.calls[0].ended, "noise {noise}: {s:?}");
        }
    }

    #[test]
    fn the_symbol_levels() {
        crate::voice::check_levels("c4fm", 12_500.0, 1.6, |air, g| synth(&DEMO, 3, air, g));
    }
}
