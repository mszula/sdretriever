//! DMR (ETSI TS 102 361-1), the open signalling only: who is on air (a repeater, a radio, direct mode), the colour
//! code, burst types and, from the voice link control headers and terminators, the talkgroup or called radio and
//! the calling radio's ID. Voice itself (AMBE+2) is not decoded.
//!
//! 4FSK at 4800 symbols/s (±648 and ±1944 Hz) through a root raised cosine (α 0.2): the FM discriminator's output
//! goes through the matching filter, a 24-symbol sync pattern marks each burst's middle and gives its timing and
//! the symbol levels; a burst is 132 symbols (264 bits): 98 bits, 10 of slot type, 48 of sync, 10 of slot type,
//! 98 bits. Voice LC headers and terminators carry 96 bits in a BPTC(196,96), checked by an RS(12,9) code over
//! GF(256) masked per type; CSBKs a CRC-CCITT masked with A5A5.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::receiver::{Mode, Receiver, Squelch};

pub const SYMBOL_RATE: f64 = 4800.0;
const BURST_SYMBOLS: usize = 132;
const SYNC_AT: usize = 54; // the sync's first symbol within a burst
const CACH_SYMBOLS: usize = 12;

/// Least share of inner symbols in a burst (see `inner_share`).
const INNER_SHARE: f32 = 0.34;

/// The sync patterns (48 bits, first bit in the top), what they mean and, for direct mode, the timeslot.
const SYNCS: [(u64, &str, Option<u8>); 9] = [
    (0x755F_D7DF_75F7, "bs_voice", None),
    (0xDFF5_7D75_DF5D, "bs_data", None),
    (0x7F7D_5DD5_7DFD, "ms_voice", None),
    (0xD5D7_F77F_D757, "ms_data", None),
    (0x5D57_7F77_57FF, "direct_voice", Some(1)),
    (0xF7FD_D5DD_FD55, "direct_data", Some(1)),
    (0x7DFF_D5F5_5D5F, "direct_voice", Some(2)),
    (0xD755_7F5F_F7F5, "direct_data", Some(2)),
    (0x77D5_5F7D_FD77, "rc", None),
];

/// Dibit to symbol: 01 → +3, 00 → +1, 10 → −1, 11 → −3.
pub(crate) fn symbol_of(dibit: u8) -> f32 {
    match dibit & 3 {
        0b01 => 3.0,
        0b00 => 1.0,
        0b10 => -1.0,
        _ => -3.0,
    }
}

fn dibit_of(v: f32, unit: f32) -> u8 {
    if v >= 2.0 * unit {
        0b01
    } else if v >= 0.0 {
        0b00
    } else if v >= -2.0 * unit {
        0b10
    } else {
        0b11
    }
}

fn sync_symbols(p: u64) -> [f32; 24] {
    let mut s = [0f32; 24];
    for (k, v) in s.iter_mut().enumerate() {
        *v = symbol_of(((p >> (46 - 2 * k)) & 3) as u8);
    }
    s
}

// ---------- coding ----------

/// GF(256) with x^8 + x^4 + x^3 + x^2 + 1, as DMR's Reed–Solomon code uses.
fn gf_mul(a: u8, b: u8) -> u8 {
    let (mut a, mut b, mut p) = (a as u16, b, 0u16);
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        a <<= 1;
        if a & 0x100 != 0 {
            a ^= 0x11D;
        }
        b >>= 1;
    }
    p as u8
}

/// RS(12,9) parity of 9 bytes: the remainder by g(x) = (x−α)(x−α²)(x−α³) = x³ + 14x² + 56x + 64.
fn rs129_parity(d: &[u8]) -> [u8; 3] {
    const G: [u8; 3] = [14, 56, 64];
    let mut r = [0u8; 3];
    for &b in d {
        let f = b ^ r[0];
        r = [r[1] ^ gf_mul(f, G[0]), r[2] ^ gf_mul(f, G[1]), gf_mul(f, G[2])];
    }
    r
}

/// CRC-CCITT (x^16 + x^12 + x^5 + 1) over bytes, register starting at `init`.
pub(crate) fn crc_ccitt(d: &[u8], init: u16) -> u16 {
    let mut c = init;
    for &b in d {
        c ^= (b as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { (c << 1) ^ 0x1021 } else { c << 1 };
        }
    }
    c
}

/// BPTC(196,96): the 196 bits deinterleaved (bit a comes from a·181 mod 196) and the 96 data bits read out of
/// rows of 15 (the first row has 3 reserved bits; rows 9–12 and the last 4 columns are Hamming parity, unused here:
/// the CRC decides).
fn bptc_data(raw: &[u8]) -> Vec<u8> {
    let de: Vec<u8> = (0..196).map(|a| raw[(a * 181) % 196]).collect();
    let mut out = Vec::with_capacity(96);
    out.extend_from_slice(&de[4..12]);
    for r in 1..9 {
        let s = 1 + 15 * r;
        out.extend_from_slice(&de[s..s + 11]);
    }
    out
}

fn bptc_encode(data: &[u8]) -> Vec<u8> {
    let mut de = vec![0u8; 196];
    de[4..12].copy_from_slice(&data[..8]);
    for r in 1..9 {
        let s = 1 + 15 * r;
        de[s..s + 11].copy_from_slice(&data[8 + 11 * (r - 1)..8 + 11 * r]);
    }
    let mut raw = vec![0u8; 196];
    for a in 0..196 {
        raw[(a * 181) % 196] = de[a];
    }
    raw
}

pub(crate) fn bytes_of(bits: &[u8]) -> Vec<u8> {
    bits.chunks(8).map(|c| c.iter().fold(0u8, |a, &b| (a << 1) | b)).collect()
}

pub(crate) fn bits_of(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().flat_map(|&b| (0..8).rev().map(move |i| (b >> i) & 1)).collect()
}

const MASK_VOICE_HEADER: u8 = 0x96;
const MASK_TERMINATOR: u8 = 0x99;
const MASK_CSBK: u16 = 0xA5A5;

/// Full link control: what kind of call, between whom.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Lc {
    /// 0: group call, 3: private (unit to unit) call; others are vendor or reserved.
    pub flco: u8,
    /// Feature set: 0 standard, 0x10 Motorola, 0x08 Hytera…
    pub fid: u8,
    pub emergency: bool,
    pub privacy: bool,
    /// Talkgroup (group call) or called radio.
    pub target: u32,
    pub source: u32,
}

fn lc_of(b: &[u8]) -> Lc {
    Lc {
        flco: b[0] & 0x3F,
        fid: b[1],
        emergency: b[2] & 0x80 != 0,
        privacy: b[2] & 0x40 != 0,
        target: u32::from_be_bytes([0, b[3], b[4], b[5]]),
        source: u32::from_be_bytes([0, b[6], b[7], b[8]]),
    }
}

/// Data type names from the slot type (TS 102 361-1 §9.3.6).
pub fn data_type_name(t: u8) -> &'static str {
    match t {
        0 => "pi_header",
        1 => "voice_lc_header",
        2 => "terminator_lc",
        3 => "csbk",
        4 => "mbc_header",
        5 => "mbc_continuation",
        6 => "data_header",
        7 => "rate_half_data",
        8 => "rate_three_quarter_data",
        9 => "idle",
        10 => "rate_one_data",
        _ => "reserved",
    }
}

// ---------- receiver ----------

#[derive(Clone, Debug, Serialize)]
pub struct Burst {
    /// Seconds into the stream.
    pub t: f64,
    /// bs_voice, bs_data, ms_voice, ms_data, direct_voice, direct_data, rc
    pub sync: &'static str,
    /// How well the sync matched (1 is perfect).
    pub score: f32,
    /// Direct mode: from the sync; base station: from the CACH (the TDMA channel bit).
    pub slot: Option<u8>,
    /// Data and control bursts: colour code and data type from the slot type.
    pub cc: Option<u8>,
    pub data_type: Option<u8>,
    /// Voice LC header or terminator with a good RS(12,9).
    pub lc: Option<Lc>,
    /// CSBK with a good CRC: opcode, feature set and its 8 data bytes.
    pub csbk: Option<(u8, u8, Vec<u8>)>,
    /// Its symbols where they were read, in levels: ±1 and ±3.
    #[serde(skip)]
    pub levels: Vec<f32>,
}

/// Root raised cosine, α = 0.2, ±4 symbols, at `sps` samples a symbol, unit sum.
pub(crate) fn rrc(sps: f64) -> Vec<f32> {
    let a = 0.2;
    let half = (4.0 * sps).round() as i64;
    let h: Vec<f64> = (-half..=half)
        .map(|n| {
            let t = n as f64 / sps;
            if t == 0.0 {
                1.0 - a + 4.0 * a / std::f64::consts::PI
            } else if (t.abs() - 1.0 / (4.0 * a)).abs() < 1e-9 {
                a / 2f64.sqrt() * ((1.0 + 2.0 / std::f64::consts::PI) * (std::f64::consts::PI / (4.0 * a)).sin() + (1.0 - 2.0 / std::f64::consts::PI) * (std::f64::consts::PI / (4.0 * a)).cos())
            } else {
                let pt = std::f64::consts::PI * t;
                ((pt * (1.0 - a)).sin() + 4.0 * a * t * (pt * (1.0 + a)).cos()) / (pt * (1.0 - (4.0 * a * t).powi(2)))
            }
        })
        .collect();
    let s: f64 = h.iter().sum();
    h.iter().map(|v| (v / s) as f32).collect()
}

/// Bursts from FM-demodulated audio at `rate` (≥ 4 samples a symbol): the matched filter, every place a sync
/// pattern fits, then each burst read around it.
pub struct Decoder {
    rate: f64,
    sps: f64,
    filter: Vec<f32>,
    /// Filtered samples kept for the current search (a burst and a half of history).
    buf: Vec<f32>,
    hist: Vec<f32>,
    /// Absolute sample index of buf[0].
    base: u64,
    last_sync: Option<u64>,
    patterns: Vec<([f32; 24], &'static str, Option<u8>)>,
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        let sps = rate / SYMBOL_RATE;
        let filter = rrc(sps);
        Self {
            rate,
            sps,
            hist: vec![0.0; filter.len()],
            filter,
            buf: Vec::new(),
            base: 0,
            last_sync: None,
            patterns: SYNCS.iter().map(|&(p, k, s)| (sync_symbols(p), k, s)).collect(),
        }
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<Burst> {
        // the matched filter, streaming (its delay is constant and the sync search absorbs it)
        let n = self.filter.len();
        for &a in audio {
            self.hist.rotate_left(1);
            self.hist[n - 1] = a;
            let v: f32 = self.filter.iter().zip(&self.hist).map(|(h, x)| h * x).sum();
            self.buf.push(v);
        }
        let sps = self.sps;
        let span = |k: f64| (k * sps).round() as usize;
        let need_before = span((SYNC_AT + CACH_SYMBOLS) as f64) + 2;
        let need_after = span((BURST_SYMBOLS - SYNC_AT) as f64) + 2;
        let mut out = Vec::new();
        let mut i = need_before;
        while i + need_after < self.buf.len() {
            let abs = self.base + i as u64;
            if self.last_sync.is_some_and(|l| abs < l + span(100.0) as u64) {
                i += 1;
                continue;
            }
            // normalised correlation with each pattern at this start; the patterns have no mean, so a tuning
            // error's offset is taken out of the samples first
            let mut pts: Vec<f32> = (0..24).map(|k| self.buf[i + span(k as f64)]).collect();
            let m = pts.iter().sum::<f32>() / 24.0;
            pts.iter_mut().for_each(|v| *v -= m);
            let energy = pts.iter().map(|v| v * v).sum::<f32>().sqrt();
            if energy <= 0.0 {
                i += 1;
                continue;
            }
            let mut best = (0f32, 0usize);
            for (pi, (p, _, _)) in self.patterns.iter().enumerate() {
                let c = p.iter().zip(&pts).map(|(a, b)| a * b).sum::<f32>() / (energy * (9.0f32 * 24.0).sqrt());
                if c > best.0 {
                    best = (c, pi);
                }
            }
            if best.0 < 0.85 {
                i += 1;
                continue;
            }
            // the peak among the next few samples
            let mut at = i;
            let mut score = best.0;
            for j in i + 1..(i + span(1.0)).min(self.buf.len() - need_after) {
                let mut pts: Vec<f32> = (0..24).map(|k| self.buf[j + span(k as f64)]).collect();
                let m = pts.iter().sum::<f32>() / 24.0;
                pts.iter_mut().for_each(|v| *v -= m);
                let e = pts.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
                let c = self.patterns[best.1].0.iter().zip(&pts).map(|(a, b)| a * b).sum::<f32>() / (e * (9.0f32 * 24.0).sqrt());
                if c > score {
                    score = c;
                    at = j;
                }
            }
            if self.inner_share(at, best.1) < INNER_SHARE {
                i = at + 1;
                continue;
            }
            let abs = self.base + at as u64;
            self.last_sync = Some(abs);
            out.push(self.read_burst(at, best.1, score, abs));
            i = at + span(100.0);
        }
        // keep enough for a burst that straddles the next block
        let keep = need_before + need_after + span(2.0);
        if self.buf.len() > keep {
            let drop = self.buf.len() - keep;
            self.buf.drain(..drop);
            self.base += drop as u64;
        }
        out
    }

    /// How many of the symbols around a sync are on the inner levels: half of them in four-level FSK, hardly any in the
    /// two-level kind. A sync is all outer symbols, so 4800 baud of that kind (D-STAR) hits one by chance every few
    /// seconds.
    fn inner_share(&self, at: usize, pattern: usize) -> f32 {
        let p = &self.patterns[pattern].0;
        let value = |k: i64| self.buf[(at as f64 + (k - SYNC_AT as i64) as f64 * self.sps).round() as usize];
        let sync: Vec<f32> = (0..24).map(|k| value(SYNC_AT as i64 + k)).collect();
        let dc = sync.iter().sum::<f32>() / 24.0;
        let unit = sync.iter().zip(p).map(|(v, s)| (v - dc) * s.signum()).sum::<f32>() / 24.0 / 3.0;
        let around = (0..BURST_SYMBOLS as i64).filter(|k| !(SYNC_AT as i64..SYNC_AT as i64 + 24).contains(k));
        let inner = around.filter(|&k| (value(k) - dc).abs() < 2.0 * unit).count();
        inner as f32 / (BURST_SYMBOLS - 24) as f32
    }

    /// The burst's symbols in levels (±1, ±3) for the picture. The sync places a burst to a sample, which at a few
    /// samples a symbol is up to a tenth of a symbol off and alone holds the levels to about 16 dB, so they are read
    /// between samples, where they lie nearest their levels.
    fn levels(&self, at: usize, dc: f32, unit: f32) -> Vec<f32> {
        let between = |x: f64| {
            let i = (x.max(0.0).floor() as usize).min(self.buf.len() - 1);
            let f = (x - i as f64).clamp(0.0, 1.0) as f32;
            self.buf[i] * (1.0 - f) + self.buf.get(i + 1).copied().unwrap_or(self.buf[i]) * f
        };
        let read = |shift: f64| -> Vec<f32> {
            (0..BURST_SYMBOLS as i64).map(|k| (between(at as f64 + shift + (k - SYNC_AT as i64) as f64 * self.sps) - dc) / unit).collect()
        };
        let off = |v: &[f32]| v.iter().map(|x| (x - (2.0 * ((x - 1.0) / 2.0).round() + 1.0).clamp(-3.0, 3.0)).powi(2)).sum::<f32>();
        (-5..=5).map(|q| read(q as f64 * 0.1)).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap()
    }

    fn read_burst(&self, at: usize, pattern: usize, score: f32, abs: u64) -> Burst {
        let sps = self.sps;
        let (p, kind, slot) = &self.patterns[pattern];
        // symbol levels from the sync (all ±3, as many of each): its mean is the offset a tuning error leaves
        let sync_vals: Vec<f32> = (0..24).map(|k| self.buf[at + (k as f64 * sps).round() as usize]).collect();
        let dc = sync_vals.iter().sum::<f32>() / 24.0;
        let unit = sync_vals.iter().zip(p).map(|(v, s)| (v - dc) * s.signum()).sum::<f32>() / 24.0 / 3.0;
        let sym = |k: i64| -> u8 {
            let idx = at as f64 + (k - SYNC_AT as i64) as f64 * sps;
            dibit_of(self.buf[idx.round() as usize] - dc, unit)
        };
        let bits: Vec<u8> = (0..BURST_SYMBOLS as i64).flat_map(|k| {
            let d = sym(k);
            [d >> 1, d & 1]
        }).collect();
        let levels = self.levels(at, dc, unit);
        let mut b = Burst { t: abs as f64 / self.rate, sync: kind, score, slot: *slot, cc: None, data_type: None, lc: None, csbk: None, levels };
        if kind.starts_with("bs") {
            // CACH before the burst: TACT bits at 0, 4, 8, 12, 14, 18, 22; the second is the TDMA channel
            let cach: Vec<u8> = (-(CACH_SYMBOLS as i64)..0).flat_map(|k| {
                let d = sym(k);
                [d >> 1, d & 1]
            }).collect();
            b.slot = Some(cach[4] + 1);
        }
        if kind.ends_with("data") {
            let slot_type: Vec<u8> = bits[98..108].iter().chain(&bits[156..166]).copied().collect();
            let st = bytes_of(&slot_type[..8])[0];
            let (cc, dt) = (st >> 4, st & 15);
            b.cc = Some(cc);
            b.data_type = Some(dt);
            let raw: Vec<u8> = bits[..98].iter().chain(&bits[166..]).copied().collect();
            let data = bytes_of(&bptc_data(&raw));
            match dt {
                1 | 2 => {
                    let mask = if dt == 1 { MASK_VOICE_HEADER } else { MASK_TERMINATOR };
                    let p = rs129_parity(&data[..9]);
                    if p.iter().zip(&data[9..12]).all(|(a, b)| a ^ mask == *b) {
                        b.lc = Some(lc_of(&data));
                    }
                }
                3 => {
                    let got = u16::from_be_bytes([data[10], data[11]]);
                    if [crc_ccitt(&data[..10], 0), !crc_ccitt(&data[..10], 0xFFFF)].iter().any(|&c| c ^ MASK_CSBK == got) {
                        b.csbk = Some((data[0] & 0x3F, data[1], data[2..10].to_vec()));
                    }
                }
                _ => {}
            }
        }
        b
    }
}

/// A call heard: who to whom, on which slot, from the first to the last sign of it.
#[derive(Clone, Debug, Serialize)]
pub struct Call {
    pub slot: Option<u8>,
    pub group: bool,
    pub target: u32,
    pub source: u32,
    pub emergency: bool,
    pub privacy: bool,
    pub fid: u8,
    pub cc: Option<u8>,
    pub first_s: f64,
    pub last_s: f64,
    /// A terminator closed it.
    pub ended: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    pub bursts: u32,
    pub voice: u32,
    pub data: u32,
    pub idle: u32,
    /// Repeater (bs), radios (ms), direct mode, or several.
    pub sources: Vec<&'static str>,
    /// Colour codes seen in slot types, most common first.
    pub colour_codes: Vec<u8>,
    pub calls: Vec<Call>,
    /// CSBK opcodes seen (trunking and other control).
    pub csbk: Vec<u8>,
    pub seconds: f64,
    /// The symbols of the bursts that counted, in levels.
    #[serde(skip)]
    levels: Vec<f32>,
}

impl Summary {
    /// The four levels of the bursts that counted.
    pub fn constellation(&self) -> Option<Constellation> {
        constellation::fsk("fsk4", &self.levels, 4)
    }

    pub fn add(&mut self, b: &Burst) {
        self.bursts += 1;
        self.levels.extend(&b.levels);
        if self.levels.len() > 20_000 {
            self.levels.drain(..self.levels.len() - 20_000);
        }
        if b.sync.ends_with("voice") {
            self.voice += 1;
        } else {
            self.data += 1;
        }
        if b.data_type == Some(9) {
            self.idle += 1;
        }
        let src = match b.sync {
            s if s.starts_with("bs") => "bs",
            s if s.starts_with("ms") => "ms",
            s if s.starts_with("direct") => "direct",
            _ => "rc",
        };
        if !self.sources.contains(&src) {
            self.sources.push(src);
        }
        if let Some(cc) = b.cc {
            if !self.colour_codes.contains(&cc) {
                self.colour_codes.push(cc);
            }
        }
        if let Some((op, _, _)) = &b.csbk {
            if !self.csbk.contains(op) {
                self.csbk.push(*op);
            }
        }
        if let Some(lc) = &b.lc {
            let group = lc.flco == 0;
            match self.calls.iter_mut().rev().find(|c| c.target == lc.target && c.source == lc.source && c.slot == b.slot && !c.ended) {
                Some(c) => {
                    c.last_s = b.t;
                    c.ended |= b.data_type == Some(2);
                }
                None => self.calls.push(Call {
                    slot: b.slot,
                    group,
                    target: lc.target,
                    source: lc.source,
                    emergency: lc.emergency,
                    privacy: lc.privacy,
                    fid: lc.fid,
                    cc: b.cc,
                    first_s: b.t,
                    last_s: b.t,
                    ended: b.data_type == Some(2),
                }),
            }
        } else if b.sync.ends_with("voice") {
            // voice going on: the call on this slot lasts
            if let Some(c) = self.calls.iter_mut().rev().find(|c| c.slot == b.slot && !c.ended) {
                c.last_s = b.t;
            }
        }
    }
}

/// The whole chain: IQ around a channel in, bursts and calls out.
pub struct Listener {
    rx: Receiver,
    dec: Decoder,
    fs: f64,
    samples: u64,
    pub summary: Summary,
    pub recent: Vec<Burst>,
    /// Bursts that nothing has confirmed yet, and the time of the last one that counted.
    waiting: Vec<Burst>,
    counted: Option<f64>,
}

/// Every burst of a channel starts on this grid, s.
const GRID_S: f64 = 0.03;
/// How long one burst can confirm another, s.
const NEAR_S: f64 = 3.0;

fn on_grid(a: f64, b: f64) -> bool {
    let steps = (a - b).abs() / GRID_S;
    (a - b).abs() < NEAR_S && (steps - steps.round()).abs() * GRID_S < 0.5e-3
}

impl Listener {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        let rx = Receiver::new(fs, offset_hz, Mode::Nfm, 12_500.0, Squelch::Off);
        let dec = Decoder::new(rx.audio_rate);
        Self { rx, dec, fs, samples: 0, summary: Summary::default(), recent: Vec::new(), waiting: Vec::new(), counted: None }
    }

    /// Returns how many bursts were added.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let audio = self.rx.process(iq);
        let mut n = 0;
        for b in self.dec.push(&audio) {
            // a sync alone may be chance: a burst counts with a check that held, or once another keeps time with it
            self.waiting.retain(|w| b.t - w.t < NEAR_S);
            let checked = b.lc.is_some() || b.csbk.is_some();
            let (agree, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting).into_iter().partition(|w| on_grid(w.t, b.t));
            self.waiting = rest;
            if !checked && agree.is_empty() && !self.counted.is_some_and(|t| on_grid(t, b.t)) {
                self.waiting.push(b);
                continue;
            }
            self.counted = Some(b.t);
            for b in agree.into_iter().chain([b]) {
                self.summary.add(&b);
                self.recent.push(b);
                n += 1;
            }
        }
        if self.recent.len() > 60 {
            let drop = self.recent.len() - 60;
            self.recent.drain(..drop);
        }
        self.summary.seconds = self.seconds();
        n
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }
}

/// One capture: a channel `offset_hz` from the centre of `iq`. None when no burst counted.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Summary> {
    let mut l = Listener::new(fs, offset_hz);
    for chunk in iq.chunks(1 << 18) {
        l.push(chunk);
    }
    (l.summary.bursts > 0).then_some(l.summary)
}

// ---------- synthesis (tests and the demo) ----------

fn burst_bits(info: &[u8], slot_type: Option<(u8, u8)>, sync: u64) -> Vec<u8> {
    let mut b = Vec::with_capacity(264);
    b.extend_from_slice(&info[..98]);
    let st: Vec<u8> = match slot_type {
        // the Golay parity is left as zeros: the receiver reads the 8 data bits only
        Some((cc, dt)) => bits_of(&[(cc << 4) | (dt & 15)]).into_iter().chain(std::iter::repeat_n(0, 12)).collect(),
        None => vec![0; 20],
    };
    b.extend_from_slice(&st[..10]);
    b.extend((0..48).map(|k| ((sync >> (47 - k)) & 1) as u8));
    b.extend_from_slice(&st[10..]);
    b.extend_from_slice(&info[98..196]);
    b
}

/// A voice LC header or terminator (`dt` 1 or 2) for a call.
pub fn lc_burst(cc: u8, dt: u8, group: bool, target: u32, source: u32) -> Vec<u8> {
    let t = target.to_be_bytes();
    let s = source.to_be_bytes();
    let mut d = vec![if group { 0 } else { 3 }, 0, 0, t[1], t[2], t[3], s[1], s[2], s[3]];
    let mask = if dt == 1 { MASK_VOICE_HEADER } else { MASK_TERMINATOR };
    d.extend(rs129_parity(&d).map(|p| p ^ mask));
    burst_bits(&bptc_encode(&bits_of(&d)), Some((cc, dt)), SYNCS[1].0)
}

fn voice_burst(g: &mut Lcg) -> Vec<u8> {
    let info: Vec<u8> = (0..196).map(|_| g.bit()).collect();
    burst_bits(&info, None, SYNCS[0].0)
}

fn idle_burst(cc: u8, g: &mut Lcg) -> Vec<u8> {
    let info: Vec<u8> = (0..196).map(|_| g.bit()).collect();
    burst_bits(&info, Some((cc, 9)), SYNCS[1].0)
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }
    fn bit(&mut self) -> u8 {
        (self.next() > 0.0) as u8
    }
}

/// A repeater's downlink: each 30 ms a CACH (TDMA channel bit set for the slot) and a burst; `slot1` and `slot2`
/// are the bursts for each slot in turn (idle filling the shorter one).
fn downlink(slot1: &[Vec<u8>], slot2: &[Vec<u8>], cc: u8, g: &mut Lcg) -> Vec<u8> {
    let n = slot1.len().max(slot2.len());
    let mut bits = Vec::new();
    for i in 0..n {
        for (s, list) in [(0u8, slot1), (1u8, slot2)] {
            let mut cach = vec![0u8; 24];
            for (k, c) in cach.iter_mut().enumerate() {
                *c = g.bit();
                if k == 4 {
                    *c = s;
                }
            }
            bits.extend(cach);
            bits.extend(list.get(i).cloned().unwrap_or_else(|| idle_burst(cc, g)));
        }
    }
    bits
}

/// The demo repeater: a group call on slot 1 (talkgroup 260, from radio 2601234), a private call on slot 2, colour
/// code 1, as complex baseband at `fs` with the channel `offset_hz` from the centre.
pub fn synth_capture(seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut g = Lcg(seed);
    let cc = 1;
    // a few idle bursts first (a receiver needs a moment), both calls over before the end
    let frames = (seconds / 0.06).floor() as usize;
    let mut s1: Vec<Vec<u8>> = (0..3).map(|_| idle_burst(cc, &mut g)).collect();
    s1.push(lc_burst(cc, 1, true, 260, 2_601_234));
    while s1.len() < frames.saturating_sub(3) {
        s1.push(voice_burst(&mut g));
    }
    s1.push(lc_burst(cc, 2, true, 260, 2_601_234));
    let mut s2: Vec<Vec<u8>> = (0..4).map(|_| idle_burst(cc, &mut g)).collect();
    s2.push(lc_burst(cc, 1, false, 2_609_999, 2_605_555));
    while s2.len() < frames / 2 + 2 {
        s2.push(voice_burst(&mut g));
    }
    s2.push(lc_burst(cc, 2, false, 2_609_999, 2_605_555));
    while s2.len() < frames {
        s2.push(idle_burst(cc, &mut g));
    }
    let bits = downlink(&s1, &s2, cc, &mut g);
    let symbols: Vec<f32> = bits.chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect();
    modulate(&symbols, seconds, fs, offset_hz, noise, &mut g)
}

/// 4FSK: symbols through the root raised cosine as frequency (648 Hz a unit), FM onto a carrier at `offset_hz`.
fn modulate(symbols: &[f32], seconds: f64, fs: f64, offset_hz: f64, noise: f32, g: &mut Lcg) -> Vec<Complex32> {
    let rate = 48_000.0;
    let sps = rate / SYMBOL_RATE;
    let h = rrc(sps);
    let n = (symbols.len() as f64 * sps) as usize;
    let mut imp = vec![0f32; n + h.len()];
    for (k, &s) in symbols.iter().enumerate() {
        imp[(k as f64 * sps).round() as usize] = s * sps as f32;
    }
    let half = h.len() / 2;
    let dev: Vec<f32> = (0..n).map(|i| h.iter().enumerate().map(|(j, &hv)| if i + j >= half && i + j - half < n { hv * imp[i + j - half] } else { 0.0 }).sum()).collect();
    let total = (seconds * fs) as usize;
    let mut phase = 0f64;
    (0..total)
        .map(|i| {
            let k = ((i as f64 * rate / fs) as usize).min(dev.len() - 1);
            phase += 2.0 * std::f64::consts::PI * (offset_hz + 648.0 * dev[k] as f64) / fs;
            Complex32::from_polar(0.3, phase as f32) + Complex32::new(noise * g.next(), noise * g.next())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_pairs_are_inverses() {
        // data syncs are the voice ones with every symbol negated: a slip of memory would break a pair
        for (v, d) in [(0, 1), (2, 3), (4, 5), (6, 7)] {
            let (a, b) = (sync_symbols(SYNCS[v].0), sync_symbols(SYNCS[d].0));
            assert!(a.iter().zip(&b).all(|(x, y)| *x == -*y), "{v}/{d}");
            assert!(a.iter().all(|s| s.abs() == 3.0));
        }
    }

    #[test]
    fn coding_round_trips() {
        // RS(12,9): the parity makes a codeword whose syndromes at α, α², α³ vanish
        let d = [0u8, 0, 0, 0, 1, 4, 0x27, 0xC7, 0x52];
        let p = rs129_parity(&d);
        let cw: Vec<u8> = d.iter().chain(&p).copied().collect();
        for root in [2u8, 4, 8] {
            let s = cw.iter().fold(0u8, |acc, &c| gf_mul(acc, root) ^ c);
            assert_eq!(s, 0, "root {root}");
        }
        let data: Vec<u8> = (0..96).map(|i| ((i * 7 + 3) % 5 == 0) as u8).collect();
        assert_eq!(bptc_data(&bptc_encode(&data)), data);
        // 181 is invertible mod 196: the interleaver is a permutation
        let mut seen = vec![false; 196];
        for a in 0..196 {
            seen[(a * 181) % 196] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn a_repeater_with_two_calls() {
        let fs = 2_000_000.0;
        for noise in [0.02, 0.15] {
            let x = synth_capture(1.5, fs, 300e3, noise, 5);
            let s = report(&x, fs, 300e3).expect("bursts");
            assert!(s.bursts >= 45, "noise {noise}: {s:?}");
            assert_eq!(s.sources, vec!["bs"]);
            assert_eq!(s.colour_codes, vec![1]);
            let g = s.calls.iter().find(|c| c.group).expect("the group call");
            assert_eq!((g.target, g.source, g.slot), (260, 2_601_234, Some(1)));
            assert!(g.ended && g.last_s - g.first_s > 1.0, "{g:?}");
            let p = s.calls.iter().find(|c| !c.group).expect("the private call");
            assert_eq!((p.target, p.source, p.slot), (2_609_999, 2_605_555, Some(2)));
            assert!(p.ended);
            assert!(s.idle > 5);
        }
    }

    #[test]
    fn the_four_levels() {
        let fs = 2_000_000.0;
        // signal to noise in the 12.5 kHz channel
        let mer = |snr: f64, err: f64| {
            let noise = crate::voice::noise_for(snr, 0.09, 12.5e3, fs);
            let s = report(&synth_capture(1.5, fs, 300e3, noise, 5), fs, 300e3 + err).expect("bursts");
            let c = s.constellation().expect("levels");
            assert_eq!((c.modulation, c.dims, c.ideal.len()), ("fsk4", 1, 4));
            c.mer_db
        };
        // the filters of the transmitter and the receiver hold a clean signal to about 22 dB, and above FM's
        // threshold the discriminator gives more than the channel had
        let (clean, noisy) = (mer(35.0, 0.0), mer(8.0, 0.0));
        assert!(clean > 19.0 && noisy < clean - 4.0 && noisy > 6.0, "{clean} {noisy}");
        // a channel tuned beside its centre: each burst's own offset comes off
        assert!(mer(35.0, 1500.0) > clean - 3.0);
    }

    #[test]
    fn a_channel_tuned_beside_its_centre() {
        // recognition finds the channel from a spectrum peak: up to ~2 kHz off
        let fs = 2_000_000.0;
        let x = synth_capture(1.5, fs, 300e3, 0.05, 6);
        for err in [-2000.0, 1500.0] {
            let s = report(&x, fs, 300e3 + err).expect("bursts");
            assert!(s.calls.iter().any(|c| c.group && c.target == 260), "{err}: {s:?}");
        }
    }

    #[test]
    fn other_digital_voice_of_the_same_speed_is_not_dmr() {
        let fs = 100_000.0;
        let bursts = |x: Vec<Complex32>| report(&x, fs, 20e3).map_or(0, |s| s.bursts);
        // six minutes of D-STAR, whose two levels hit a sync every four seconds
        let dstar: u32 = (0..18).map(|seed| bursts(crate::dstar::synth_capture(20.0, fs, 20e3, 0.05, seed))).sum();
        assert_eq!(dstar, 0);
        assert_eq!(bursts(crate::ysf::synth_capture(20.0, fs, 20e3, 0.05, 1)), 0);
        assert_eq!(bursts(crate::p25::synth_capture(20.0, fs, 20e3, 0.05, 1)), 0);
    }

    #[test]
    fn noise_and_plain_fm_have_no_bursts() {
        let mut g = Lcg(9);
        let fs = 2_000_000.0;
        let x: Vec<Complex32> = (0..(fs * 1.0) as usize).map(|_| Complex32::new(0.2 * g.next(), 0.2 * g.next())).collect();
        assert!(report(&x, fs, 300e3).is_none());
        // an FM tone (a voice channel humming)
        let mut ph = 0f64;
        let y: Vec<Complex32> = (0..(fs * 1.0) as usize)
            .map(|i| {
                ph += 2.0 * std::f64::consts::PI * (300e3 + 2000.0 * (2.0 * std::f64::consts::PI * 800.0 * i as f64 / fs).sin()) / fs;
                Complex32::from_polar(0.3, ph as f32)
            })
            .collect();
        assert!(report(&y, fs, 300e3).is_none());
    }
}

#[cfg(test)]
mod probe {
    use super::*;

    #[test]
    #[ignore]
    fn best_correlation() {
        let fs = 2_000_000.0;
        let x = synth_capture(0.5, fs, 300e3, 0.02, 5);
        let mut rx = Receiver::new(fs, 300e3, Mode::Nfm, 12_500.0, Squelch::Off);
        let audio = rx.process(&x);
        let sps = rx.audio_rate / SYMBOL_RATE;
        let h = rrc(sps);
        let f: Vec<f32> = (0..audio.len()).map(|i| h.iter().enumerate().map(|(j, &hv)| if i + j >= h.len() / 2 && i + j - h.len() / 2 < audio.len() { hv * audio[i + j - h.len() / 2] } else { 0.0 }).sum()).collect();
        let (mn, mx) = f.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        println!("audio rate {} sps {sps:.3} len {} range {mn:.3}..{mx:.3}", rx.audio_rate, f.len());
        let p = sync_symbols(SYNCS[1].0);
        let mut best = (0f32, 0usize);
        for i in 0..f.len() - (24.0 * sps) as usize - 2 {
            let pts: Vec<f32> = (0..24).map(|k| f[i + (k as f64 * sps).round() as usize]).collect();
            let e = pts.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
            let c = p.iter().zip(&pts).map(|(a, b)| a * b).sum::<f32>() / (e * (9.0f32 * 24.0).sqrt());
            if c.abs() > best.0.abs() {
                best = (c, i);
            }
        }
        println!("best bs_data correlation {best:?}");
        let mut d = Decoder::new(rx.audio_rate);
        let all: Vec<Burst> = audio.chunks(3000).flat_map(|c| d.push(c)).collect();
        for b in &all {
            println!("  {:.3} {} {:.2} slot {:?} cc {:?} dt {:?} lc {}", b.t, b.sync, b.score, b.slot, b.cc, b.data_type, b.lc.is_some());
        }
        let got = all.len();
        let mut d2 = Decoder::new(rx.audio_rate);
        let inv: Vec<f32> = audio.iter().map(|v| -v).collect();
        let got2 = d2.push(&inv).len();
        println!("decoder bursts {got}, inverted in one block {got2}");
    }
}
