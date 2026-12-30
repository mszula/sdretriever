//! LoRa: Semtech's chirp spread spectrum, as LoRaWAN sensors and meters, Meshtastic nodes and many private links
//! use it on 433, 470, 868 and 915 MHz. Every symbol is a chirp sweeping the channel once; where it starts carries
//! SF bits. A packet opens with a run of plain upchirps, two sync-word chirps and 2¼ downchirps, which together
//! give its timing and frequency error; then the header (always at the most robust coding) and the payload.
//!
//! The bit-level chain (whitening, header checksum, CRC, Hamming codes, diagonal interleaving, Gray mapping, the
//! reduced rate of the header block and of low data rate optimisation) follows gr-lora_sdr (Tapparel et al.,
//! EPFL), which was checked over the air against SX127x and SX126x chips. The transmit side here is a literal
//! transcription of its encoder; the receive side is written as its inverse, so tests in both directions check one
//! against the other.
//!
//! Finding packets: bursts in a short-time spectrum give each packet's channel and width; the channel goes to four
//! samples per chip; dechirped windows find the preamble for each spreading factor (and with inverted IQ, as
//! gateways send downlinks); up and down chirps split the offset into timing and frequency, and the preamble's
//! drift gives the clock error between the radios (at SF11 and SF12 it moves a symbol by whole bins within a
//! packet). Every symbol is then sampled on its own grid and the timing tracked as the packet goes.

use std::f64::consts::PI;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::{ComplexDecimator, cut_out, lowpass, resample_poly};
use crate::fm::Mixer;
use crate::lora_mac::{self, Fanet, LoRaWan, LoraAprs, Mesh, MeshCore};

/// Samples per chip the channel is brought to: enough to interpolate a symbol's samples anywhere in time.
const OS: usize = 4;
/// 62.5 kHz is MeshCore's in most countries; LoRaWAN and Meshtastic use the rest.
pub const BANDWIDTHS: [f64; 4] = [62.5e3, 125e3, 250e3, 500e3];
/// Plain upchirps needed to call it a preamble (LoRaWAN sends 8, Meshtastic 16).
const MIN_RUN: usize = 4;
pub const SYNC_LORAWAN: u8 = 0x34;
pub const SYNC_MESHTASTIC: u8 = 0x2b;
/// Any private network's; MeshCore's too.
pub const SYNC_PRIVATE: u8 = 0x12;
/// FANET's, always at SF7: 868.2 MHz (866.2 in India) 250 kHz wide, 920.8 MHz 500 kHz wide in the Americas and Oceania,
/// 923.2 MHz 125 kHz wide in East Asia.
pub const SYNC_FANET: u8 = 0xF1;

/// Where LoRa works anywhere in the world, MHz: EU433, CN470, CN779, EU868/IN865/RU864, and 902–928 (US915,
/// AU915, AS923, KR920).
pub const BANDS: [(f64, f64); 5] = [(433.0, 435.0), (470.0, 510.0), (779.0, 787.0), (863.0, 870.0), (902.0, 928.0)];

pub fn in_bands(hz: f64) -> bool {
    BANDS.iter().any(|&(lo, hi)| (lo * 1e6..=hi * 1e6).contains(&hz))
}

#[derive(Clone, Debug, Serialize)]
pub struct Packet {
    /// Seconds from the start of the capture to the first data symbol.
    pub at_s: f64,
    /// The carrier as measured (its frequency error included), from the capture's centre.
    pub offset_hz: f64,
    pub sf: u8,
    pub bw_hz: f64,
    /// None when the two sync chirps were not at multiples of 8 bins.
    pub sync_word: Option<u8>,
    /// Inverted IQ: what gateways send to devices.
    pub inverted: bool,
    /// The header's checksum held; length, coding rate and the CRC flag are only real then.
    pub header: bool,
    pub length: u8,
    /// 1–4 for 4/5–4/8.
    pub cr: u8,
    pub has_crc: bool,
    /// None: no CRC sent, or the packet was cut off.
    pub crc_ok: Option<bool>,
    pub ldro: bool,
    pub snr_db: f32,
    #[serde(skip)]
    pub payload: Vec<u8>,
    /// The data symbols as read (for diagnostics).
    #[serde(skip)]
    pub symbols: Vec<u32>,
    pub lorawan: Option<LoRaWan>,
    pub mesh: Option<Mesh>,
    pub core: Option<MeshCore>,
    pub aprs: Option<LoraAprs>,
    pub fanet: Option<Fanet>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub packets: Vec<Packet>,
    pub seconds: f64,
}

// ---------- the bit chain ----------

/// The whitening sequence: an 8-bit LFSR (taps 0xB8) from 0xFF, one byte per payload byte.
fn whitening(len: usize) -> Vec<u8> {
    let mut s = 0xffu8;
    (0..len)
        .map(|_| {
            let v = s;
            s = s << 1 | ((s & 0xb8).count_ones() & 1) as u8;
            v
        })
        .collect()
}

/// CRC-16/CCITT (polynomial 0x1021, initial 0), most significant bit first.
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { crc << 1 ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

/// The payload CRC as LoRa sends it: over all but the last two bytes, then XORed with those two.
fn payload_crc(p: &[u8]) -> Option<u16> {
    let n = p.len();
    (n >= 2).then(|| crc16(&p[..n - 2]) ^ p[n - 1] as u16 ^ (p[n - 2] as u16) << 8)
}

/// The explicit header's 5-bit checksum over its three nibbles (length high, length low, CR and CRC flag).
fn header_checksum(h: [u8; 3]) -> u8 {
    let b = |n: usize, i: u32| (h[n] >> i) & 1;
    let c4 = b(0, 3) ^ b(0, 2) ^ b(0, 1) ^ b(0, 0);
    let c3 = b(0, 3) ^ b(1, 3) ^ b(1, 2) ^ b(1, 1) ^ b(2, 0);
    let c2 = b(0, 2) ^ b(1, 3) ^ b(1, 0) ^ b(2, 3) ^ b(2, 1);
    let c1 = b(0, 1) ^ b(1, 2) ^ b(1, 0) ^ b(2, 2) ^ b(2, 1) ^ b(2, 0);
    let c0 = b(0, 0) ^ b(1, 1) ^ b(2, 3) ^ b(2, 2) ^ b(2, 1) ^ b(2, 0);
    c4 << 4 | c3 << 3 | c2 << 2 | c1 << 1 | c0
}

/// A nibble as a codeword of `cr` + 4 bits: the nibble's bits lowest first, then the parity bits (gr-lora_sdr's
/// hamming_enc, whose `data_bin` is the nibble most significant bit first).
fn hamming_encode(nib: u8, cr: u8) -> u8 {
    let d = [(nib >> 3) & 1, (nib >> 2) & 1, (nib >> 1) & 1, nib & 1];
    if cr == 1 {
        return d[3] << 4 | d[2] << 3 | d[1] << 2 | d[0] << 1 | (d[0] ^ d[1] ^ d[2] ^ d[3]);
    }
    let p0 = d[3] ^ d[2] ^ d[1];
    let p1 = d[2] ^ d[1] ^ d[0];
    let p2 = d[3] ^ d[2] ^ d[0];
    let p3 = d[3] ^ d[1] ^ d[0];
    (d[3] << 7 | d[2] << 6 | d[1] << 5 | d[0] << 4 | p0 << 3 | p1 << 2 | p2 << 1 | p3) >> (4 - cr)
}

/// The nibble back: the nearest codeword at 4/7 and 4/8 (one wrong bit corrected), the data bits as they are at
/// 4/5 and 4/6 (which only detect).
fn hamming_decode(cw: u8, cr: u8) -> u8 {
    let len = cr + 4;
    let bit = |i: u8| (cw >> (len - 1 - i)) & 1;
    let raw = bit(0) | bit(1) << 1 | bit(2) << 2 | bit(3) << 3;
    if cr < 3 {
        return raw;
    }
    (0..16u8).min_by_key(|&n| ((hamming_encode(n, cr) ^ cw).count_ones(), n != raw)).unwrap_or(raw)
}

/// `sf_app` codewords of `cw_len` bits into `cw_len` symbols (gr-lora_sdr's interleaver, index for index); a
/// reduced-rate symbol gets a parity bit and a zero below its `sf_app` bits.
fn interleave(cws: &[u8], sf_app: usize, cw_len: usize, reduced: bool) -> Vec<u32> {
    (0..cw_len)
        .map(|i| {
            let mut v = 0u32;
            for j in 0..sf_app {
                let c = (i as isize - j as isize - 1).rem_euclid(sf_app as isize) as usize;
                v = v << 1 | ((cws[c] >> (cw_len - 1 - i)) & 1) as u32;
            }
            if reduced { v << 2 | (v.count_ones() & 1) << 1 } else { v }
        })
        .collect()
}

/// The inverse: `cw_len` symbols of `sf_app` bits into `sf_app` codewords.
fn deinterleave(syms: &[u32], sf_app: usize, cw_len: usize) -> Vec<u8> {
    let mut cws = vec![0u8; sf_app];
    for (i, &s) in syms.iter().enumerate().take(cw_len) {
        for j in 0..sf_app {
            let c = (i as isize - j as isize - 1).rem_euclid(sf_app as isize) as usize;
            cws[c] |= (((s >> (sf_app - 1 - j)) & 1) as u8) << (cw_len - 1 - i);
        }
    }
    cws
}

/// Inverse Gray code (each bit the XOR of itself and all above it).
fn gray_decode(v: u32) -> u32 {
    let (mut x, mut s) = (v, v >> 1);
    while s != 0 {
        x ^= s;
        s >>= 1;
    }
    x
}

/// A received symbol (the dechirped peak's bin) to the interleaver's bits: one less (the transmitter adds one),
/// Gray-mapped; reduced rate keeps the top `sf` − 2 bits, rounding to the nearest multiple of four.
fn demap(idx: u32, sf: usize, reduced: bool) -> u32 {
    let n = 1u32 << sf;
    let v = if reduced { ((idx + 1) % n) >> 2 } else { (idx + n - 1) % n };
    v ^ (v >> 1)
}

/// Low data rate optimisation: on when a symbol lasts over 16 ms (SF11 and SF12 at 125 kHz, SF12 at 250 kHz).
pub fn ldro(sf: u8, bw: f64) -> bool {
    (1u64 << sf) as f64 * 1e3 / bw > 16.0
}

/// Nibbles of one block of symbols.
fn block_nibbles(syms: &[u32], sf: usize, sf_app: usize, cr: u8, reduced: bool) -> Vec<u8> {
    let v: Vec<u32> = syms.iter().map(|&s| demap(s, sf, reduced)).collect();
    deinterleave(&v, sf_app, 4 + cr as usize).into_iter().map(|cw| hamming_decode(cw, cr)).collect()
}

#[derive(Clone, Copy, Debug)]
struct Header {
    length: u8,
    cr: u8,
    crc: bool,
}

fn header(n: &[u8]) -> Option<Header> {
    let check = (n[3] & 1) << 4 | n[4];
    let length = n[0] << 4 | n[1];
    let cr = n[2] >> 1;
    (check == header_checksum([n[0], n[1], n[2]]) && length > 0 && (1..=4).contains(&cr)).then_some(Header { length, cr, crc: n[2] & 1 == 1 })
}

/// Symbols after the header block.
fn payload_symbols(sf: usize, h: &Header, ldro: bool) -> usize {
    // the header block already holds sf − 7 payload nibbles
    let nibbles = 2 * h.length as isize + 4 * h.crc as isize - (sf as isize - 7);
    if nibbles <= 0 {
        return 0;
    }
    let per = (sf - 2 * ldro as usize) as isize;
    ((nibbles + per - 1) / per) as usize * (4 + h.cr as usize)
}

/// The payload from all of a packet's symbols, and whether its CRC held (None without one).
fn payload(syms: &[u32], sf: usize, h: &Header, ldro: bool) -> Option<(Vec<u8>, Option<bool>)> {
    let need = 8 + payload_symbols(sf, h, ldro);
    if syms.len() < need {
        return None;
    }
    let mut nib = block_nibbles(&syms[..8], sf, sf - 2, 4, true)[5..].to_vec();
    let sf_app = if ldro { sf - 2 } else { sf };
    for b in syms[8..need].chunks(4 + h.cr as usize) {
        nib.extend(block_nibbles(b, sf, sf_app, h.cr, ldro));
    }
    let l = h.length as usize;
    if nib.len() < 2 * l + 4 * h.crc as usize {
        return None;
    }
    let ws = whitening(l);
    let bytes: Vec<u8> = (0..l).map(|i| (nib[2 * i] | nib[2 * i + 1] << 4) ^ ws[i]).collect();
    let crc = h.crc.then(|| {
        let got = (0..4).fold(0u16, |a, k| a | (nib[2 * l + k] as u16) << (4 * k));
        payload_crc(&bytes) == Some(got)
    });
    Some((bytes, crc))
}

/// All the data symbols of a packet that has neither a header nor a CRC (both ends know its length and coding). Its
/// first block is still at the most robust coding, and the payload starts right there.
pub(crate) fn bare_symbols(len: usize, sf: usize, cr: u8) -> usize {
    8 + (2 * len).saturating_sub(sf - 2).div_ceil(sf) * (4 + cr as usize)
}

/// The payload of such a packet.
pub(crate) fn bare_payload(syms: &[u32], sf: usize, cr: u8, len: usize) -> Option<Vec<u8>> {
    let syms = syms.get(..bare_symbols(len, sf, cr))?;
    let mut nib = block_nibbles(&syms[..8], sf, sf - 2, 4, true);
    for b in syms[8..].chunks(4 + cr as usize) {
        nib.extend(block_nibbles(b, sf, sf, cr, false));
    }
    Some(whitening(len).iter().enumerate().map(|(i, w)| (nib[2 * i] | nib[2 * i + 1] << 4) ^ w).collect())
}

// ---------- transmitter (tests and the demo) ----------

/// Nibbles as symbols: the first block at the most robust coding, the rest at `cr`.
fn chirps(nib: &[u8], sf: usize, cr: u8, ldro: bool) -> Vec<u32> {
    let n = 1u32 << sf;
    let mut syms = Vec::new();
    let (mut i, mut first) = (0, true);
    while first || i < nib.len() {
        let reduced = first || ldro;
        let sf_app = if reduced { sf - 2 } else { sf };
        let cr = if first { 4 } else { cr };
        let cws: Vec<u8> = (0..sf_app).map(|k| hamming_encode(nib.get(i + k).copied().unwrap_or(0), cr)).collect();
        i += sf_app;
        syms.extend(interleave(&cws, sf_app, 4 + cr as usize, reduced).into_iter().map(|v| (gray_decode(v) + 1) % n));
        first = false;
    }
    syms
}

/// The symbols of a packet without a header or a CRC.
pub(crate) fn bare_chirps(payload: &[u8], sf: usize, cr: u8) -> Vec<u32> {
    let nib: Vec<u8> = payload.iter().zip(whitening(payload.len())).flat_map(|(b, w)| [(b ^ w) & 15, (b ^ w) >> 4]).collect();
    chirps(&nib, sf, cr, false)
}

#[derive(Clone, Debug)]
pub struct Tx {
    pub sf: u8,
    pub bw: f64,
    /// 1–4 for 4/5–4/8.
    pub cr: u8,
    pub sync_word: u8,
    pub preamble: usize,
    pub crc: bool,
    pub inverted: bool,
}

impl Tx {
    pub fn ldro(&self) -> bool {
        ldro(self.sf, self.bw)
    }

    /// The data symbols (chirp start bins) for `payload`, explicit header and CRC included.
    pub fn symbols(&self, payload: &[u8]) -> Vec<u32> {
        let len = payload.len() as u8;
        let h = [len >> 4, len & 15, self.cr << 1 | self.crc as u8];
        let c = header_checksum(h);
        let mut nib = vec![h[0], h[1], h[2], c >> 4, c & 15];
        for (b, w) in payload.iter().zip(whitening(payload.len())) {
            nib.extend([(b ^ w) & 15, (b ^ w) >> 4]);
        }
        if let Some(c) = payload_crc(payload).filter(|_| self.crc) {
            nib.extend([c & 15, c >> 4 & 15, c >> 8 & 15, c >> 12].map(|v| v as u8));
        }
        chirps(&nib, self.sf as usize, self.cr, self.ldro())
    }

    /// Symbols on air: preamble, sync word, 2¼ downchirps and data.
    pub fn airtime(&self, payload: &[u8]) -> f64 {
        (self.preamble as f64 + 4.25 + self.symbols(payload).len() as f64) * (1u64 << self.sf) as f64 / self.bw
    }

    /// Adds the packet, starting `start_s` seconds after the first sample of `x` (rate `fs`; may be negative),
    /// `offset_hz` from the centre, amplitude `amp`. `ppm`: the transmitter's clock error, which moves its carrier
    /// (`carrier_hz` × ppm) and stretches its chips alike. The phase is computed in closed form, so a packet added
    /// in pieces across buffers stays continuous.
    #[allow(clippy::too_many_arguments)]
    pub fn add_to(&self, x: &mut [Complex32], fs: f64, start_s: f64, payload: &[u8], offset_hz: f64, carrier_hz: f64, ppm: f64, amp: f32) {
        self.add_symbols(x, fs, start_s, &self.symbols(payload), offset_hz, carrier_hz, ppm, amp);
    }

    /// The same with the data symbols as they are.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_symbols(&self, x: &mut [Complex32], fs: f64, start_s: f64, syms: &[u32], offset_hz: f64, carrier_hz: f64, ppm: f64, amp: f32) {
        let n = (1u64 << self.sf) as f64;
        let k = 1.0 + ppm * 1e-6;
        let ts = n / (self.bw * k);
        // (start bin, length in symbols, downchirp)
        let mut segs: Vec<(f64, f64, bool)> = vec![(0.0, 1.0, false); self.preamble];
        segs.push(((self.sync_word >> 4) as f64 * 8.0, 1.0, false));
        segs.push(((self.sync_word & 15) as f64 * 8.0, 1.0, false));
        segs.extend([(0.0, 1.0, true), (0.0, 1.0, true), (0.0, 0.25, true)]);
        segs.extend(syms.iter().map(|&s| (s as f64, 1.0, false)));
        let starts: Vec<f64> = segs.iter().scan(0.0, |t, s| {
            let a = *t;
            *t += s.1;
            Some(a)
        }).collect();
        let total = starts.last().unwrap() + segs.last().unwrap().1;
        let cfo = offset_hz + carrier_hz * ppm * 1e-6;
        let first = ((start_s * fs).ceil().max(0.0)) as usize;
        let last = (((start_s + total * ts) * fs).floor() as isize).min(x.len() as isize - 1);
        if last < first as isize {
            return;
        }
        let mut seg = 0;
        for i in first..=last as usize {
            let t = i as f64 / fs;
            let sym = (t - start_s) / ts;
            while seg + 1 < segs.len() && sym >= starts[seg + 1] {
                seg += 1;
            }
            let u = (sym - starts[seg]).max(0.0);
            let (s0, _, down) = segs[seg];
            // cycles since the segment started: every whole chirp (and the quarter) ends on a whole cycle
            let cycles = if down {
                n * (0.5 * u - 0.5 * u * u)
            } else {
                let a = s0 / n;
                n * ((a - 0.5) * u + 0.5 * u * u - (u - 1.0 + a).max(0.0))
            };
            let chirp = 2.0 * PI * cycles.rem_euclid(1.0) * if self.inverted { -1.0 } else { 1.0 };
            let carrier = 2.0 * PI * (cfo * t).rem_euclid(1.0);
            x[i] += Complex32::from_polar(amp, (chirp + carrier) as f32);
        }
    }

    /// The packet alone, from its first sample.
    pub fn modulate(&self, payload: &[u8], fs: f64, offset_hz: f64, carrier_hz: f64, ppm: f64, amp: f32) -> Vec<Complex32> {
        let len = (self.airtime(payload) / (1.0 + ppm * 1e-6) * fs).ceil() as usize + 1;
        let mut x = vec![Complex32::default(); len];
        self.add_to(&mut x, fs, 0.0, payload, offset_hz, carrier_hz, ppm, amp);
        x
    }
}

// ---------- receiver ----------

struct Dechirper {
    n: usize,
    up: Vec<Complex32>,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex32>,
}

impl Dechirper {
    fn new(sf: u8) -> Self {
        let n = 1usize << sf;
        let up = (0..n)
            .map(|i| {
                let k = i as f64;
                Complex32::from_polar(1.0, (2.0 * PI * (k * k / (2.0 * n as f64) - 0.5 * k).rem_euclid(1.0)) as f32)
            })
            .collect();
        Self { n, up, fft: FftPlanner::new().plan_fft_forward(n), buf: vec![Complex32::default(); n] }
    }

    /// `x` times the conjugate reference: upchirps (with `down`, downchirps) become tones.
    fn dechirp(&mut self, x: &[Complex32], down: bool) {
        for ((b, &v), &r) in self.buf.iter_mut().zip(x).zip(&self.up) {
            *b = if down { v * r } else { v * r.conj() };
        }
    }

    fn spectrum(&mut self, x: &[Complex32], down: bool) -> &[Complex32] {
        self.dechirp(x, down);
        self.fft.process(&mut self.buf);
        &self.buf
    }
}

/// The strongest bin, and how far it stands over the mean of all bins.
fn peak(s: &[Complex32]) -> (usize, f32) {
    let (mut k, mut best, mut sum) = (0, 0f32, 0f32);
    for (i, v) in s.iter().enumerate() {
        let p = v.norm_sqr();
        sum += p;
        if p > best {
            best = p;
            k = i;
        }
    }
    (k, if sum > 0.0 { best * s.len() as f32 / sum } else { 0.0 })
}

fn signed(k: usize, n: usize) -> isize {
    if k > n / 2 { k as isize - n as isize } else { k as isize }
}

fn circ(a: usize, b: usize, n: usize) -> usize {
    let d = a.abs_diff(b);
    d.min(n - d)
}

/// Where the peak really lies, as a fraction of a bin from `k` (for a plain DFT of a tone this is exact).
fn frac_bin(s: &[Complex32], k: usize) -> f64 {
    let n = s.len();
    let (a, b, c) = (s[(k + n - 1) % n], s[k], s[(k + 1) % n]);
    let den = b * 2.0 - a - c;
    if den.norm_sqr() == 0.0 {
        return 0.0;
    }
    ((a - c) / den).re as f64
}

/// The frequency of the tone a dechirped window holds, in bins (signed): its strongest bin and where between the
/// neighbours the peak really lies. (The phase turning from sample to sample would say the same without noise,
/// but at large N a small angle is many bins.)
fn tone(dc: &mut Dechirper, x: &[Complex32], down: bool) -> f64 {
    let s = dc.spectrum(x, down);
    let (k, _) = peak(s);
    signed(k, s.len()) as f64 + frac_bin(s, k).clamp(-0.5, 0.5)
}

/// Least squares y ≈ a + b·x.
fn line(x: &[f64], y: &[f64]) -> (f64, f64) {
    let n = x.len() as f64;
    let (mx, my) = (x.iter().sum::<f64>() / n, y.iter().sum::<f64>() / n);
    let sxx: f64 = x.iter().map(|v| (v - mx).powi(2)).sum();
    let sxy: f64 = x.iter().zip(y).map(|(a, b)| (a - mx) * (b - my)).sum();
    let b = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    (my - b * mx, b)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The channel at `offset_hz`, at `OS` samples per chip and limited to its own band.
fn channelize(iq: &[Complex32], fs: f64, offset_hz: f64, bw: f64) -> Vec<Complex32> {
    let out = OS as f64 * bw;
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let d = ((fs / (2.0 * out)).floor() as usize).max(1);
    let x = if d >= 2 {
        // a short filter is enough here: nothing folds onto the channel until fs/d − bw
        let mut y = Vec::with_capacity(x.len() / d + 1);
        ComplexDecimator::new(lowpass(8 * d + 1, fs / d as f64 / 2.0, fs), d).process(&x, &mut y);
        y
    } else {
        x
    };
    let (num, den) = ((out * d as f64).round() as u64, fs.round() as u64);
    let g = gcd(num, den);
    let y = resample_poly(&x, (num / g) as usize, (den / g) as usize);
    let mut z = Vec::with_capacity(y.len());
    ComplexDecimator::new(lowpass(61, 0.62 * bw, out), 1).process(&y, &mut z);
    z
}

/// `out.len()` samples of the channel from chip time `t`, `chip` apart (the transmitter's chips on our clock),
/// interpolated from the 4× signal, with the frequency error `f` (bins) taken out. False past either end.
fn sample(x4: &[Complex32], t: f64, chip: f64, f: f64, out: &mut [Complex32]) -> bool {
    let n = out.len();
    let first = (t * OS as f64).floor() as isize - 1;
    let last = ((t + n as f64 * chip) * OS as f64).ceil() as isize + 2;
    if first < 0 || last >= x4.len() as isize {
        return false;
    }
    let w = -f / n as f64;
    for (i, o) in out.iter_mut().enumerate() {
        let tc = t + i as f64 * chip;
        let pos = tc * OS as f64;
        let k = pos.floor() as usize;
        let mu = (pos - k as f64) as f32;
        let (a, b, c, d) = (x4[k - 1], x4[k], x4[k + 1], x4[k + 2]);
        // Catmull–Rom
        let v = b + (c - a) * (0.5 * mu) + (a * 2.0 - b * 5.0 + c * 4.0 - d) * (0.5 * mu * mu) + (b * 3.0 - a - c * 3.0 + d) * (0.5 * mu * mu * mu);
        *o = v * Complex32::from_polar(1.0, (2.0 * PI * (w * tc).rem_euclid(1.0)) as f32);
    }
    true
}

/// Reads data symbols one after another on the packet's grid, following the timing as it drifts.
struct Reader<'a> {
    x4: &'a [Complex32],
    /// Frequency error, bins.
    f: f64,
    /// First data symbol, chips; symbol spacing; chip spacing (both on our clock).
    t: f64,
    step: f64,
    chip: f64,
    adj: f64,
    rate: f64,
    thr: f32,
    buf: Vec<Complex32>,
}

impl Reader<'_> {
    /// Symbol `k`: its bin and how clearly it stood out. Windows a quarter chip early and late tell which way the
    /// timing has drifted (the peak is highest where a window starts exactly with its symbol).
    fn symbol(&mut self, dc: &mut Dechirper, k: usize) -> Option<(u32, f32)> {
        let t = self.t + k as f64 * self.step + self.adj;
        if !sample(self.x4, t, self.chip, self.f, &mut self.buf) {
            return None;
        }
        let (idx, r) = peak(dc.spectrum(&self.buf, false));
        let mut power = |dt: f64, buf: &mut Vec<Complex32>| {
            if sample(self.x4, t + dt, self.chip, self.f, buf) { dc.spectrum(buf, false)[idx].norm_sqr() } else { 0.0 }
        };
        let mut buf = std::mem::take(&mut self.buf);
        if r >= self.thr {
            let (late, early) = (power(0.25, &mut buf), power(-0.25, &mut buf));
            if late + early > 0.0 {
                let e = ((late - early) / (late + early)) as f64;
                self.rate += 0.01 * e;
                self.adj += 0.1 * e;
            }
        }
        self.buf = buf;
        self.adj += self.rate;
        Some((idx as u32, r))
    }
}

/// The preamble's timing on the 4× signal: each chirp sampled where the grid says it starts, with the frequency
/// error out. Aligned like that, a chirp wraps at its window's edge and dechirps to a clean tone, whose frequency
/// is how late the window is (chips). A line through those gives the start of the last chirp `p` and the symbol
/// spacing `step`, refined twice; `count` chirps before the last are used.
fn refine(dc: &mut Dechirper, x4: &[Complex32], f: f64, mut p: f64, mut step: f64, count: usize) -> (f64, f64) {
    let n = dc.n;
    let nf = n as f64;
    let mut buf = vec![Complex32::default(); n];
    for _ in 0..2 {
        let (mut ks, mut rs) = (Vec::new(), Vec::new());
        for j in 1..=count {
            let t = p - j as f64 * step;
            if !sample(x4, t, step / nf, f, &mut buf) {
                continue;
            }
            let r = tone(dc, &buf, false);
            ks.push(-(j as f64));
            rs.push(r);
        }
        if ks.is_empty() {
            break;
        }
        let (a, b) = if ks.len() >= 4 { line(&ks, &rs) } else { (rs.iter().sum::<f64>() / rs.len() as f64, 0.0) };
        // a window late by r: its chirp started r sooner; later and later windows: symbols come sooner
        p -= a;
        step = (step - b).clamp(nf * (1.0 - 60e-6), nf * (1.0 + 60e-6));
    }
    (p, step)
}

/// A packet whose preamble is the run of windows `run` (on the grid of `x1`, one sample per chip). With `bare` it has no
/// header, and that many symbols are read after the first eight.
#[allow(clippy::too_many_arguments)]
fn decode(
    dc: &mut Dechirper,
    x1: &[Complex32],
    x4: &[Complex32],
    run: (usize, usize),
    looks: &[(usize, f32)],
    sf: u8,
    bw: f64,
    inverted: bool,
    thr: f32,
    bare: Option<usize>,
) -> Option<(Packet, usize)> {
    let n = dc.n;
    let (ni, nf) = (n as isize, n as f64);
    let (k0, k1) = run;
    let best = (k0..=k1).max_by(|&a, &b| looks[a].1.total_cmp(&looks[b].1))?;
    // a grid on which the preamble's chirps sit at bin 0
    let u0 = signed(looks[best].0, n);
    let at = |k: isize| k * ni - u0;
    let fits = |s: isize| s >= 0 && s as usize + n <= x1.len();
    let win = |s: isize| &x1[s as usize..s as usize + n];
    // the first two downchirps after the run (a window there is more down than up)
    let mut down = None;
    for k in (k1 as isize - 1)..=(k1 as isize + 6) {
        let (a, b) = (at(k), at(k + 1));
        if !fits(a) || !fits(b) {
            continue;
        }
        let (_, up) = peak(dc.spectrum(win(a), false));
        let (da, ra) = peak(dc.spectrum(win(a), true));
        let (db, rb) = peak(dc.spectrum(win(b), true));
        if ra >= thr && rb >= thr && ra > up && circ(da, db, n) <= 1 {
            down = Some(k);
            break;
        }
    }
    let j = down?;
    // preamble windows, the last (which may reach into the sync word) only when there are few
    let mut pre: Vec<isize> = ((k0 as isize + 1)..=(j - 4)).filter(|&k| fits(at(k))).collect();
    if pre.len() < 3 {
        pre = ((k0 as isize)..=(j - 3)).filter(|&k| fits(at(k))).collect();
    }
    if pre.len() < 2 {
        return None;
    }
    // the frequency error's fraction of a bin: how the phase turns from one upchirp to the next (timing does not
    // enter, as every window cuts its chirps at the same place)
    let z: Vec<Complex32> = pre
        .iter()
        .map(|&k| {
            dc.dechirp(win(at(k)), false);
            dc.buf.iter().sum()
        })
        .collect();
    let turn: Complex32 = z.windows(2).map(|w| w[1] * w[0].conj()).sum();
    let f_frac = turn.arg() as f64 / (2.0 * PI);
    // upchirps come out at f + d, downchirps at f − d (d: how late a window starts after its symbol)
    let ups: Vec<f64> = pre.iter().map(|&k| tone(dc, win(at(k)), false)).collect();
    let down = (tone(dc, win(at(j)), true) + tone(dc, win(at(j + 1)), true)) / 2.0;
    let up = ups.iter().sum::<f64>() / ups.len() as f64;
    let f = ((up + down) / 2.0 - f_frac).round() + f_frac;
    // where the last preamble chirp starts, from the coarse timing, then refined on the 4× signal
    let d = ups.iter().map(|u| u - f).sum::<f64>() / ups.len() as f64;
    // the run's first window may hold only part of the first chirp
    let count = (j - 4 - k0 as isize).clamp(1, 12) as usize;
    let (p, step) = refine(dc, x4, f, at(j - 3) as f64 - d, nf, count);
    let chip = step / nf;
    let mut rd = Reader { x4, f, t: p + 5.25 * step, step, chip, adj: 0.0, rate: 0.0, thr, buf: vec![Complex32::default(); n] };

    // the sync word: two chirps at multiples of 8 bins, as they are (no shift by one)
    let mut sync = [0u8; 2];
    let mut sync_ok = true;
    for (i, s) in sync.iter_mut().enumerate() {
        if !sample(x4, p + (i + 1) as f64 * step, chip, f, &mut rd.buf) {
            return None;
        }
        let (k, _) = peak(dc.spectrum(&rd.buf, false));
        let nib = ((k as f64 / 8.0).round() as usize) % 16;
        sync_ok &= circ(k, nib * 8, n) <= 2;
        *s = nib as u8;
    }

    // the header block, then as many symbols as the header says
    let sfu = sf as usize;
    let lowrate = ldro(sf, bw);
    let mut syms = Vec::new();
    let mut ratios = Vec::new();
    for k in 0..8 + bare.unwrap_or(0) {
        let Some((s, r)) = rd.symbol(dc, k) else { break };
        syms.push(s);
        ratios.push(r);
    }
    let h = (syms.len() == 8 && bare.is_none()).then(|| header(&block_nibbles(&syms, sfu, sfu - 2, 4, true))).flatten();
    let mut pk = Packet {
        at_s: rd.t / bw,
        offset_hz: f * bw / nf,
        sf,
        bw_hz: bw,
        sync_word: sync_ok.then_some(sync[0] << 4 | sync[1]),
        inverted,
        header: h.is_some(),
        length: 0,
        cr: 0,
        has_crc: false,
        crc_ok: None,
        ldro: lowrate,
        snr_db: 0.0,
        payload: Vec::new(),
        symbols: Vec::new(),
        lorawan: None,
        mesh: None,
        core: None,
        aprs: None,
        fanet: None,
    };
    let mut symbols = 8;
    if let Some(h) = h {
        pk.length = h.length;
        pk.cr = h.cr;
        pk.has_crc = h.crc;
        let total = 8 + payload_symbols(sfu, &h, lowrate).max(payload_symbols(sfu, &h, !lowrate));
        for k in 8..total {
            let Some((s, r)) = rd.symbol(dc, k) else { break };
            syms.push(s);
            ratios.push(r);
        }
        // low data rate optimisation as the symbol time says, or the other way if only that gives a good CRC
        let mut got = payload(&syms, sfu, &h, lowrate);
        if h.crc && got.as_ref().is_none_or(|(_, c)| *c != Some(true)) {
            if let Some(alt) = payload(&syms, sfu, &h, !lowrate).filter(|(_, c)| *c == Some(true)) {
                got = Some(alt);
                pk.ldro = !lowrate;
            }
        }
        symbols = 8 + payload_symbols(sfu, &h, pk.ldro);
        if let Some((bytes, crc)) = got {
            pk.crc_ok = crc;
            // CRC-less packets are taken only from gateways (LoRaWAN downlinks carry none, by the standard)
            if crc == Some(true) || (crc.is_none() && inverted) {
                interpret(&mut pk, &bytes);
                pk.payload = bytes;
            }
        }
    }
    // signal to noise in the channel from how far the peaks stood out: ratio ≈ N·snr / (1 + snr)
    let used = &ratios[..symbols.min(ratios.len())];
    if !used.is_empty() {
        let snr = used.iter().map(|&r| (r as f64 / (nf - r as f64).max(1.0)).max(1e-4)).sum::<f64>() / used.len() as f64;
        pk.snr_db = (10.0 * snr.log10()) as f32;
    }
    pk.symbols = syms;
    let end = rd.t + symbols as f64 * step + rd.adj;
    Some((pk, (end / nf).ceil().max(0.0) as usize))
}

/// What the payload is: LoRaWAN and FANET by their public sync words, Meshtastic by its own (or, with any other, when
/// the public channel's key opens it), LoRa APRS by its mark, MeshCore by how its packets are built.
fn interpret(pk: &mut Packet, bytes: &[u8]) {
    match pk.sync_word {
        Some(SYNC_LORAWAN) => pk.lorawan = lora_mac::lorawan(bytes, pk.inverted),
        Some(SYNC_MESHTASTIC) if !pk.inverted => pk.mesh = lora_mac::meshtastic(bytes, false),
        _ if !pk.inverted => {
            // neither the mark of LoRa APRS nor a broadcast on a mesh starts like a type of FANET's
            pk.fanet = Some(SYNC_FANET).filter(|&s| pk.sync_word == Some(s)).and_then(|_| lora_mac::fanet(bytes));
            if pk.fanet.is_some() {
                return;
            }
            pk.aprs = lora_mac::lora_aprs(bytes);
            if pk.aprs.is_some() {
                return;
            }
            pk.mesh = lora_mac::meshtastic(bytes, true);
            if pk.mesh.is_none() && pk.sync_word == Some(SYNC_PRIVATE) {
                // an advert says enough by itself, and so does a message the public key opens; the rest only on the bandwidths nearly every MeshCore network uses,
                // away from home-made links at LoRa's usual 125 kHz
                pk.core = lora_mac::meshcore(bytes).filter(|c| c.node.is_some() || c.text.is_some() || matches!(pk.bw_hz as u32, 62_500 | 250_000));
            }
        }
        _ => {}
    }
}

/// Packets of spreading factor `sf` in one channel.
fn find(x1: &[Complex32], x4: &[Complex32], sf: u8, bw: f64, inverted: bool, bare: Option<usize>) -> Vec<Packet> {
    let n = 1usize << sf;
    let wins = x1.len() / n;
    let mut out = Vec::new();
    if wins < MIN_RUN + 4 {
        return out;
    }
    let mut dc = Dechirper::new(sf);
    // noise alone tops ln N times its mean; a preamble chirp stands far above that. The short chirps of packets without a
    // header stand lower, but there the caller checks what was read
    let thr = if bare.is_some() { 2.2 } else { 4.0 } * (n as f32).ln();
    let looks: Vec<(usize, f32)> = (0..wins).map(|k| peak(dc.spectrum(&x1[k * n..(k + 1) * n], false))).collect();
    let mut k = 0;
    while k < wins {
        if looks[k].1 < thr {
            k += 1;
            continue;
        }
        let mut e = k;
        while e + 1 < wins && looks[e + 1].1 >= thr && circ(looks[e + 1].0, looks[k].0, n) <= 1 {
            e += 1;
        }
        if e + 1 - k < MIN_RUN {
            k = e + 1;
            continue;
        }
        match decode(&mut dc, x1, x4, (k, e), &looks, sf, bw, inverted, thr, bare) {
            Some((p, end)) => {
                out.push(p);
                k = end.max(e + 1);
            }
            None => k = e + 1,
        }
    }
    out
}

/// Packets in one channel of a stretch of capture: every spreading factor, plain and inverted IQ.
fn channel(iq: &[Complex32], fs: f64, offset_hz: f64, bw: f64, t0: f64) -> Vec<Packet> {
    let mut x4 = channelize(iq, fs, offset_hz, bw);
    let mut out = Vec::new();
    for inverted in [false, true] {
        if inverted {
            x4.iter_mut().for_each(|v| *v = v.conj());
        }
        let x1: Vec<Complex32> = x4.iter().step_by(OS).copied().collect();
        for sf in 7..=12u8 {
            for mut p in find(&x1, &x4, sf, bw, inverted, None) {
                p.at_s += t0;
                // the conjugate turned the frequency error around
                p.offset_hz = offset_hz + if inverted { -p.offset_hz } else { p.offset_hz };
                out.push(p);
            }
        }
    }
    out
}

/// Packets without a header in one channel of a stretch, for each spreading factor in `sfs`: the first eight symbols of
/// each packet and as many after them as go with it there. Where a packet ends is not known here, so the last ones may be
/// noise.
pub(crate) fn bare(iq: &[Complex32], fs: f64, offset_hz: f64, bw: f64, sfs: &[(u8, usize)]) -> Vec<Packet> {
    let x4 = cut_out(iq.len(), fs, offset_hz, (0.51 * bw, 0.73 * bw), OS as f64 * bw, |at, out| out.copy_from_slice(&iq[at..at + out.len()]));
    let x1: Vec<Complex32> = x4.iter().step_by(OS).copied().collect();
    let mut out: Vec<Packet> = sfs.iter().flat_map(|&(sf, more)| find(&x1, &x4, sf, bw, false, Some(more))).collect();
    out.iter_mut().for_each(|p| p.offset_hz += offset_hz);
    out
}

/// A stretch with energy in a channel: when (samples at the capture rate) and where (from the centre, Hz).
#[derive(Clone, Debug)]
struct Burst {
    start: usize,
    end: usize,
    offset_hz: f64,
    width_hz: f64,
    /// Its width at a quarter of its own peak: next to a strong transmitter `width_hz` takes in that one's skirt.
    core_hz: f64,
    /// Strong from its first moment to its last with only noise around it, so all of it lies between `start` and `end`.
    whole: bool,
}

fn percentile(v: &mut [f32], p: f64) -> f32 {
    v.sort_by(f32::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

/// Runs of true, joining gaps of up to `gap`.
fn runs(on: &[bool], gap: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, &v) in on.iter().enumerate() {
        if !v {
            continue;
        }
        match out.last_mut() {
            Some(r) if i - r.1 <= gap + 1 => r.1 = i,
            _ => out.push((i, i)),
        }
    }
    out
}

fn box_smooth(v: &[f32], w: usize) -> Vec<f32> {
    let h = w / 2;
    (0..v.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(h), (i + h + 1).min(v.len()));
            v[a..b].iter().sum::<f32>() / (b - a) as f32
        })
        .collect()
}

/// Packet-sized bursts between `lo_hz` and `hi_hz` (from the centre): a short-time spectrum (bins of ~4 kHz,
/// rows of ~2 ms) against each bin's floor, smoothed over ~25 kHz and 10 ms, so a packet a few dB under the noise
/// still stands out; then per channel, its stretches in time, and for each the band its spectrum fills.
fn bursts(len: usize, fs: f64, lo_hz: f64, hi_hz: f64, known: &[Known], read: &impl Fn(usize, &mut [Complex32])) -> Vec<Burst> {
    let m = ((fs / 4000.0) as usize).next_power_of_two().clamp(256, 4096);
    let bin = fs / m as f64;
    let per_row = ((0.002 * fs / m as f64).round() as usize).max(1);
    let row = per_row * m;
    let rows = len / row;
    let k_lo = ((lo_hz / bin).ceil() as i64).max(-(m as i64) / 2 + 1);
    let k_hi = ((hi_hz / bin).floor() as i64).min(m as i64 / 2 - 1);
    if rows < 3 || k_hi - k_lo < 8 {
        return Vec::new();
    }
    let cols = (k_hi - k_lo + 1) as usize;
    let fft = FftPlanner::new().plan_fft_forward(m);
    let win = crate::sweep::hann(m);
    let mut p = vec![0f32; rows * cols];
    let mut buf = vec![Complex32::default(); m];
    for r in 0..rows {
        for f in 0..per_row {
            read(r * row + f * m, &mut buf);
            for (b, &w) in buf.iter_mut().zip(&win) {
                *b *= w;
            }
            fft.process(&mut buf);
            for c in 0..cols {
                p[r * cols + c] += buf[(k_lo + c as i64).rem_euclid(m as i64) as usize].norm_sqr();
            }
        }
    }
    // each bin's noise power: its 20th percentile over time, scaled up to the mean (a cell sums `per_row`
    // exponential values, whose 20th percentile lies below their mean by a known factor: Wilson–Hilferty), and
    // held near the range's typical floor (a packet filling most of a short capture would be its own floor)
    let k = per_row as f64;
    let below = (1.0 - 1.0 / (9.0 * k) - 0.8416 * (1.0 / (9.0 * k)).sqrt()).powi(3) as f32;
    let mut floor: Vec<f32> = (0..cols)
        .map(|c| {
            let mut v: Vec<f32> = (0..rows).map(|r| p[r * cols + c]).collect();
            percentile(&mut v, 0.2) / below
        })
        .collect();
    let typical = percentile(&mut floor.clone(), 0.5);
    for f in &mut floor {
        *f = f.min(2.0 * typical).max(1e-20);
    }
    let mut e: Vec<f32> = p.iter().enumerate().map(|(i, &v)| v / floor[i % cols] - 1.0).collect();
    for k in known {
        let (r0, r1) = ((k.from_s * fs / row as f64).max(0.0) as usize, ((k.to_s * fs / row as f64).max(0.0) as usize + 1).min(rows));
        let col = |hz: f64| ((hz / bin).round() as i64 - k_lo).clamp(0, cols as i64) as usize;
        let (c0, c1) = (col(k.lo_hz), col(k.hi_hz));
        (r0..r1).for_each(|r| e[r * cols + c0..r * cols + c1.max(c0)].fill(0.0));
    }
    // two scales: ~25 kHz × 10 ms for short packets, ~100 kHz × 100 ms for long weak ones (at SF11 and SF12 LoRa
    // still decodes well under the noise, and its packets last half a second and more)
    let scales = [(25e3, 5usize, 7.0f32), (100e3, 50, 5.0)].map(|(hz, t, k)| (((hz / bin).round() as usize).max(1), t.min(rows), k));
    let maps: Vec<(Vec<f32>, f32)> = scales
        .iter()
        .map(|&(bf, bt, k)| {
            let mut s = vec![0f32; rows * cols];
            for r in 0..rows {
                s[r * cols..(r + 1) * cols].copy_from_slice(&box_smooth(&e[r * cols..(r + 1) * cols], bf));
            }
            for c in 0..cols {
                let col: Vec<f32> = (0..rows).map(|r| s[r * cols + c]).collect();
                for (r, v) in box_smooth(&col, bt).into_iter().enumerate() {
                    s[r * cols + c] = v;
                }
            }
            // averaging that many exponential values leaves σ ≈ 1/√count (Hann's neighbouring bins are not
            // independent, hence the margin)
            (s, (k * 1.5 / ((per_row * bf * bt) as f32).sqrt()).max(0.03))
        })
        .collect();
    let mut out = Vec::new();
    // each scale on its own: the long one blurs neighbouring channels together, the short one keeps them apart
    for (&(_, bt, k), (map, thr)) in scales.iter().zip(&maps) {
        let active: Vec<bool> = (0..cols).map(|c| (0..rows).any(|r| map[r * cols + c] > *thr)).collect();
        for (c0, c1) in runs(&active, 2) {
            if (c1 - c0 + 1) as f64 * bin < 30e3 {
                continue;
            }
            let wide = c1 - c0 + 1;
            let prof: Vec<f32> = (0..rows).map(|r| e[r * cols + c0..=r * cols + c1].iter().sum::<f32>() / wide as f32).collect();
            let sig = 1.5 / ((per_row * wide * bt) as f32).sqrt();
            let on: Vec<bool> = box_smooth(&prof, bt).into_iter().map(|v| v > (k * sig).max(0.02)).collect();
            let gap = (0.03 * fs / row as f64).round() as usize;
            for (r0, r1) in runs(&on, gap) {
                if r1 - r0 < 1 {
                    continue;
                }
                for (f_lo, f_hi, core) in bands(&e, cols, (r0, r1), (c0, c1), bin) {
                    let strong = strong_part(&e, cols, (r0, r1), (f_lo.ceil() as usize, f_hi.floor() as usize), per_row);
                    let (a, b) = strong.unwrap_or((r0, r1));
                    let (f_lo, f_hi) = ((k_lo as f64 + f_lo) * bin, (k_lo as f64 + f_hi) * bin);
                    out.push(Burst {
                        start: a * row,
                        end: (b + 1) * row,
                        offset_hz: (f_lo + f_hi) / 2.0,
                        width_hz: f_hi - f_lo,
                        core_hz: core * bin,
                        whole: strong.is_some(),
                    });
                }
            }
        }
    }
    out
}

/// Something another decoder has read already: when, s, and where, Hz from the centre. A search for LoRa next to a drone's
/// link that hops over the whole band would otherwise try every setting on every one of its packets.
#[derive(Clone, Copy, Debug)]
pub struct Known {
    pub from_s: f64,
    pub to_s: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
}

/// The rows of a burst (rows `r0..=r1`, columns `c0..=c1`) that a strong transmitter fills, when the rest of it is only
/// noise: smoothing in time stretches a short burst, and a weak packet around a strong burst is not noise.
fn strong_part(e: &[f32], cols: usize, (r0, r1): (usize, usize), (c0, c1): (usize, usize), per_row: usize) -> Option<(usize, usize)> {
    let wide = c1 + 1 - c0;
    let level: Vec<f32> = (r0..=r1).map(|r| e[r * cols + c0..=r * cols + c1].iter().sum::<f32>() / wide as f32).collect();
    // 5 dB over the noise shows in every row
    let (a, b) = (level.iter().position(|&v| v > 3.0)?, level.iter().rposition(|&v| v > 3.0)?);
    // the rows next to it hold its edges
    let rest: Vec<f32> = level.iter().enumerate().filter(|&(i, _)| i + 1 < a || i > b + 1).map(|(_, &v)| v).collect();
    let noise = 1.5 / ((per_row * wide * rest.len().max(1)) as f32).sqrt();
    (rest.iter().sum::<f32>() <= (0.03 + 3.0 * noise) * rest.len() as f32).then_some((r0 + a.saturating_sub(1), (r0 + b + 1).min(r1)))
}

/// The bands that the bursts in columns `c0..=c1` and rows `r0..=r1` fill, in bins (edges at half a bin): around
/// the strongest bin while above half its level, then again in what is left (channels on air at the same time). With
/// each, how many bins around its peak stand above a quarter of it.
fn bands(e: &[f32], cols: usize, (r0, r1): (usize, usize), (c0, c1): (usize, usize), bin: f64) -> Vec<(f64, f64, f64)> {
    let pad = (100e3 / bin) as usize;
    let (a, b) = (c0.saturating_sub(pad), (c1 + pad).min(cols - 1));
    let spec: Vec<f32> = (a..=b).map(|c| (r0..=r1).map(|r| e[r * cols + c]).sum::<f32>() / (r1 - r0 + 1) as f32).collect();
    let mut spec = box_smooth(&spec, ((5e3 / bin).round() as usize).max(1) | 1);
    let mut level = percentile(&mut spec[c0 - a..=c1 - a].to_vec(), 0.7);
    if level < 0.5 {
        // under the noise: smooth more before looking for the edges
        spec = box_smooth(&spec, ((20e3 / bin).round() as usize).max(1) | 1);
        level = percentile(&mut spec[c0 - a..=c1 - a].to_vec(), 0.7);
    }
    let mut out = Vec::new();
    let half = level / 2.0;
    for _ in 0..4 {
        let Some((top, &peak)) = spec[c0 - a..=c1 - a].iter().enumerate().max_by(|x, y| x.1.total_cmp(y.1)) else { break };
        // another channel at the same time must stand as high as the first did
        if !out.is_empty() && peak < level {
            break;
        }
        let top = top + c0 - a;
        let above = |i: usize| spec[i] > half;
        let (mut lo, mut hi) = (top, top);
        while lo > 0 && (above(lo - 1) || (lo > 1 && above(lo - 2))) {
            lo -= 1;
        }
        while hi + 1 < spec.len() && (above(hi + 1) || (hi + 2 < spec.len() && above(hi + 2))) {
            hi += 1;
        }
        // the first may be faint and narrow; another one must look like a whole channel
        if (hi - lo + 1) as f64 * bin >= if out.is_empty() { 30e3 } else { 90e3 } {
            let core = |v: &&f32| **v > peak / 4.0;
            let core = spec[lo..=top].iter().rev().take_while(core).count() + spec[top + 1..=hi].iter().take_while(core).count();
            out.push(((a + lo) as f64 - 0.5, (a + hi) as f64 + 0.5, core as f64));
        }
        spec[lo..=hi].iter_mut().for_each(|v| *v = f32::MIN);
    }
    out
}

/// LoRa packets between `lo_hz` and `hi_hz` from the centre of a capture at `fs`.
pub fn scan(iq: &[Complex32], fs: f64, lo_hz: f64, hi_hz: f64) -> Vec<Packet> {
    scan_by(iq.len(), fs, lo_hz, hi_hz, &[], |at, out: &mut [Complex32]| out.copy_from_slice(&iq[at..at + out.len()]))
}

/// The same over `len` samples that `read` hands out on request (a long monitor stretch stays in cs8 that way), leaving
/// out what is `known`.
pub fn scan_by(len: usize, fs: f64, lo_hz: f64, hi_hz: f64, known: &[Known], read: impl Fn(usize, &mut [Complex32])) -> Vec<Packet> {
    // a weak packet may show only in pieces, and its preamble (a quarter of a second at SF12) may be among the
    // faint parts: widen each stretch, and join the pieces of one channel. A strong burst needs none of that, and
    // other systems send plenty of them (four aircraft on ADS-L made the whole search ten times slower)
    let mut found: Vec<Burst> = Vec::new();
    for mut b in bursts(len, fs, lo_hz, hi_hz, known, &read) {
        let (before, after) = if b.whole { (0.005, 0.005) } else { (0.3, 0.06) };
        let (before, after) = ((before * fs) as usize, (after * fs) as usize);
        b.start = b.start.saturating_sub(before);
        b.end = (b.end + after).min(len);
        match found.iter_mut().find(|o| (o.offset_hz - b.offset_hz).abs() < 60e3 && b.start <= o.end && o.start <= b.end) {
            Some(o) => {
                // keep the clearer estimate of where the channel is: the widest one
                if b.width_hz > o.width_hz {
                    (o.offset_hz, o.width_hz) = (b.offset_hz, b.width_hz);
                }
                o.core_hz = o.core_hz.min(b.core_hz);
                o.whole &= b.whole;
                (o.start, o.end) = (o.start.min(b.start), o.end.max(b.end));
            }
            None => found.push(b),
        }
    }
    let mut out: Vec<Packet> = Vec::new();
    for b in found {
        let (s, e) = (b.start, b.end);
        let mut seg = vec![Complex32::default(); e - s];
        read(s, &mut seg);
        // the bandwidth nearest to how wide it looked first
        let mut order = BANDWIDTHS;
        order.sort_by(|x, y| (b.width_hz / x).ln().abs().total_cmp(&(b.width_hz / y).ln().abs()));
        for bw in order {
            if b.offset_hz.abs() + 0.6 * bw > fs / 2.0 {
                continue;
            }
            // only what looks narrow, and only with a header read: a piece of a wider chirp passes for a preamble here
            let narrow = bw < 125e3;
            if narrow && b.core_hz > 1.6 * bw {
                continue;
            }
            let found = channel(&seg, fs, b.offset_hz, bw, s as f64 / fs);
            if found.is_empty() || narrow && !found.iter().any(|p| p.header) {
                continue;
            }
            for p in found {
                // the same packet seen from two channel guesses (half a bandwidth apart, the chirp aliases into
                // the window): keep the one that decoded better
                let grade = |k: &Packet| (k.crc_ok == Some(true)) as u8 * 2 + k.header as u8;
                let same = |q: &Packet| q.sf == p.sf && q.bw_hz == p.bw_hz && (q.at_s - p.at_s).abs() < (1u64 << p.sf) as f64 / p.bw_hz && (q.offset_hz - p.offset_hz).abs() < p.bw_hz;
                match out.iter_mut().find(|q| same(q)) {
                    Some(q) if (grade(&p), p.snr_db) > (grade(q), q.snr_db) => *q = p,
                    Some(_) => {}
                    None => out.push(p),
                }
            }
            break;
        }
    }
    out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    out
}

/// For recognition: packets around a target (from the centre), if any.
pub fn report(iq: &[Complex32], fs: f64, lo_hz: f64, hi_hz: f64) -> Option<Report> {
    let packets = scan(iq, fs, lo_hz, hi_hz);
    (!packets.is_empty()).then(|| Report { packets, seconds: iq.len() as f64 / fs })
}

// ---------- the demo's transmitters ----------

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn gauss(&mut self) -> f32 {
        (0..4).map(|_| (self.next() as f32 / (1u64 << 31) as f32) - 0.5).sum::<f32>() * 1.7
    }
}

/// One of the demo's transmitters: a packet every `every` seconds from `phase` on.
struct Demo {
    hz: f64,
    every: f64,
    phase: f64,
    ppm: f64,
    amp: f32,
}

const DEMO: [Demo; 5] = [
    // two Meshtastic nodes on Europe's public channel (869.525 MHz, LongFast), one heard through a relay
    Demo { hz: 869.525e6, every: 12.0, phase: 0.0, ppm: 6.0, amp: 0.3 },
    Demo { hz: 869.525e6, every: 12.0, phase: 6.0, ppm: -9.0, amp: 0.12 },
    // a LoRaWAN sensor on 868.1 MHz, SF7
    Demo { hz: 868.1e6, every: 10.0, phase: 2.0, ppm: 11.0, amp: 0.2 },
    // a MeshCore repeater on 433.65 MHz with the community's narrow settings for the band
    Demo { hz: 433.65e6, every: 9.0, phase: 4.5, ppm: 4.0, amp: 0.2 },
    // an amateur's weather station on LoRa APRS, SF12: a packet takes four seconds
    Demo { hz: 433.775e6, every: 18.0, phase: 13.45, ppm: -3.0, amp: 0.15 },
];

fn demo_packet(i: usize, k: u64, (lat, lon): (f64, f64)) -> (Tx, Vec<u8>) {
    let mesh = Tx { sf: 11, bw: 250e3, cr: 1, sync_word: SYNC_MESHTASTIC, preamble: 16, crc: true, inverted: false };
    match i {
        0 => {
            let (from, id) = (0x2f6a_91c4u32, 0x5100_0000 + k as u32);
            let body = match k % 4 {
                1 => (67, lora_mac::battery_payload(87, 4.02)),
                3 => (1, b"Hello from the demo".to_vec()),
                _ => (4, lora_mac::user_payload(from, "SDRetriever demo", "SDRT", 43)),
            };
            (mesh, lora_mac::mesh_packet(from, id, 3, "LongFast", body.0, &body.1))
        }
        1 => {
            let (from, id) = (0x8c3e_07b2u32, 0x7300_0000 + k as u32);
            let body = match k % 4 {
                1 => (67, lora_mac::battery_payload(101, 4.9)),
                3 => (3, lora_mac::position_payload(lat + 0.03, lon - 0.02, 140, 16)),
                _ => (4, lora_mac::user_payload(from, "Rooftop relay", "RFTP", 9)),
            };
            let mut p = lora_mac::mesh_packet(from, id, 3, "LongFast", body.0, &body.1);
            // relayed once on the way here
            p[12] = 3 << 5 | 2;
            (mesh, p)
        }
        4 => {
            let tx = Tx { sf: 12, bw: 125e3, cr: 1, sync_word: SYNC_PRIVATE, preamble: 8, crc: true, inverted: false };
            (tx, lora_mac::aprs_payload(&format!("DEMOWX-13>APLRG1:_01010000c090s005g012t0{}h85b10132 LoRa demo", 41 + k % 3)))
        }
        3 => {
            let tx = Tx { sf: 8, bw: 62.5e3, cr: 4, sync_word: SYNC_PRIVATE, preamble: 32, crc: true, inverted: false };
            let public = || lora_mac::core_message(1_790_000_000 + k as u32, "Demo hiker: nice view from up here");
            (tx, if k % 3 == 2 { public() } else { lora_mac::core_advert(0x5D3E_0A71, 2, "Demo repeater", (lat - 0.02, lon + 0.04), 1) })
        }
        _ => {
            // unconfirmed uplink from a TTN address, frame counter k, port 2, 6 bytes, MIC
            let mut p = vec![0x40, 0x2a, 0x4f, 0x0b, 0x26, 0x00, k as u8, (k >> 8) as u8, 0x02];
            p.extend([0x13, 0x57, 0x9b, 0xdf, 0x24, 0x68, 0x9a, 0xbc, 0xde, 0xf0]);
            (Tx { sf: 7, bw: 125e3, cr: 1, sync_word: SYNC_LORAWAN, preamble: 8, crc: true, inverted: false }, p)
        }
    }
}

/// Adds the demo's LoRa transmitters that fall in a capture centred on `center_hz` at `fs`, whose first sample is
/// `t0` seconds into the demo; those that say where they are stand around `place`.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64, place: (f64, f64)) {
    let span = x.len() as f64 / fs;
    for (i, d) in DEMO.iter().enumerate() {
        if (d.hz - center_hz).abs() > fs / 2.0 - 150e3 {
            continue;
        }
        // packets that started up to 5 s before the capture may still be on the air
        let first = ((t0 - 5.0 - d.phase) / d.every).ceil().max(0.0) as u64;
        let mut k = first;
        while d.phase + k as f64 * d.every < t0 + span {
            let (tx, payload) = demo_packet(i, k, place);
            let start = d.phase + k as f64 * d.every - t0;
            tx.add_to(x, fs, start, &payload, d.hz - center_hz, d.hz, d.ppm, d.amp);
            k += 1;
        }
    }
}

/// Adds a paraglider in a thermal and a weather station near `lat`, `lon`, both made up, to a capture `t0` seconds into
/// the demo: FANET on Europe's channel, between what else the demo sends there.
pub fn add_fanet_demo(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64, lat: f64, lon: f64) {
    let hz = 868.2e6;
    if (hz - center_hz).abs() > fs / 2.0 - 150e3 {
        return;
    }
    let east = lon + 1.0 / (111.32 * lat.to_radians().cos());
    let tx = Tx { sf: 7, bw: 250e3, cr: 1, sync_word: SYNC_FANET, preamble: 8, crc: true, inverted: false };
    // the paraglider every 5 s, its name and the station every 10 s
    for (what, every, phase, ppm, amp) in [(0, 5.0, 2.55, 5.0, 0.12), (1, 10.0, 4.8, 5.0, 0.12), (2, 10.0, 7.8, -7.0, 0.2)] {
        let mut k = ((t0 - 1.0 - phase) / every).ceil().max(0.0);
        while phase + k * every < t0 + x.len() as f64 / fs {
            let t = phase + k * every;
            let payload = match what {
                0 => {
                    // rounds of 40 m at 9.5 m/s, 1.6 m/s up, for ten minutes at a time
                    let (radius, speed, climb) = (40.0, 9.5, 1.6);
                    let turn = speed * t / radius;
                    let (n, e) = (3.0 + radius * turn.cos() / 1e3, -2.0 + radius * turn.sin() / 1e3);
                    let track = (turn.to_degrees() + 90.0).rem_euclid(360.0);
                    let (lat, lon, alt) = (lat + n / 111.32, lon + e * (east - lon), 700.0 + climb * (t % 600.0));
                    let body = lora_mac::fanet_tracking(1, lat, lon, alt, speed, climb, track);
                    lora_mac::fanet_payload(0xDE, 0x0FA1, 1, &body)
                }
                1 => lora_mac::fanet_payload(0xDE, 0x0FA1, 2, b"Demo paraglider"),
                _ => {
                    let gust = 6.0 + (k % 4.0) * 0.5;
                    let body = lora_mac::fanet_weather(lat + 0.02, lon - 1.5 * (east - lon), 11.5, (4.5, gust, 240.0), 58.0, 931.0);
                    lora_mac::fanet_payload(0xDE, 0x0FA2, 4, &body)
                }
            };
            tx.add_to(x, fs, t - t0, &payload, hz - center_hz, hz, ppm, amp);
            k += 1.0;
        }
    }
}

/// `seconds` of capture with the demo's transmitters over Gaussian noise, as cs8.
pub fn synth_demo(fs: f64, center_hz: f64, t0: f64, seconds: f64, place: (f64, f64), seed: u64) -> Vec<u8> {
    let mut rng = Lcg(seed ^ 0x1024);
    let mut x: Vec<Complex32> = (0..(fs * seconds) as usize).map(|_| Complex32::new(rng.gauss(), rng.gauss()) * (3.0 / 128.0)).collect();
    add_demo(&mut x, fs, center_hz, t0, place);
    x.iter().flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Noise(Lcg);

    impl Noise {
        fn add(&mut self, x: &mut [Complex32], sigma: f32) {
            for v in x.iter_mut() {
                *v += Complex32::new(self.0.gauss(), self.0.gauss()) * sigma;
            }
        }
    }

    fn bytes(n: usize, seed: u64) -> Vec<u8> {
        let mut r = Lcg(seed);
        (0..n).map(|_| r.next() as u8).collect()
    }

    #[test]
    fn whitening_matches_the_table() {
        // gr-lora_sdr's whitening_seq, first 16
        assert_eq!(whitening(16), [0xFF, 0xFE, 0xFC, 0xF8, 0xF0, 0xE1, 0xC2, 0x85, 0x0B, 0x17, 0x2F, 0x5E, 0xBC, 0x78, 0xF1, 0xE3]);
    }

    #[test]
    fn hamming_corrects_one_bit_at_4_7_and_4_8() {
        for cr in 3..=4 {
            for nib in 0..16 {
                let cw = hamming_encode(nib, cr);
                assert_eq!(hamming_decode(cw, cr), nib);
                for b in 0..cr + 4 {
                    assert_eq!(hamming_decode(cw ^ 1 << b, cr), nib, "cr {cr} nibble {nib} bit {b}");
                }
            }
        }
        for cr in 1..=2 {
            for nib in 0..16 {
                assert_eq!(hamming_decode(hamming_encode(nib, cr), cr), nib);
            }
        }
    }

    #[test]
    fn bits_round_trip_for_every_setting() {
        for sf in 7..=12u8 {
            for bw in [125e3, 500e3] {
                for cr in 1..=4u8 {
                    for (len, crc) in [(1, false), (2, true), (13, true), (40, true), (40, false)] {
                        let tx = Tx { sf, bw, cr, sync_word: 0x12, preamble: 8, crc, inverted: false };
                        let p = bytes(len, sf as u64 * 100 + cr as u64);
                        let syms = tx.symbols(&p);
                        let s = sf as usize;
                        let h = header(&block_nibbles(&syms[..8], s, s - 2, 4, true)).expect("header");
                        assert_eq!((h.length as usize, h.cr, h.crc), (len, cr, crc));
                        assert_eq!(syms.len(), 8 + payload_symbols(s, &h, tx.ldro()), "sf {sf} cr {cr} len {len}");
                        let (got, ok) = payload(&syms, s, &h, tx.ldro()).expect("payload");
                        assert_eq!(got, p, "sf {sf} bw {bw} cr {cr} len {len}");
                        assert_eq!(ok, crc.then_some(true));
                    }
                }
            }
        }
    }

    /// One packet over noise at `fs`, `offset_hz` from the centre, starting `lead` seconds in.
    fn capture(tx: &Tx, payload: &[u8], fs: f64, offset_hz: f64, carrier_hz: f64, ppm: f64, lead: f64, sigma: f32) -> Vec<Complex32> {
        let len = ((lead * 2.0 + tx.airtime(payload)) * fs) as usize;
        let mut x = vec![Complex32::default(); len];
        tx.add_to(&mut x, fs, lead, payload, offset_hz, carrier_hz, ppm, 0.25);
        Noise(Lcg(7)).add(&mut x, sigma);
        x
    }

    #[test]
    fn lorawan_uplink_at_sf7() {
        let tx = Tx { sf: 7, bw: 125e3, cr: 1, sync_word: SYNC_LORAWAN, preamble: 8, crc: true, inverted: false };
        let p = [0x40, 0x34, 0x12, 0x0b, 0x26, 0x00, 0x05, 0x00, 0x02, 0x11, 0x22, 0x33, 0x44, 1, 2, 3, 4];
        // 868.1 MHz, 150 kHz off a 1 MS/s capture, the transmitter 12 ppm fast (10.4 kHz high)
        let x = capture(&tx, &p, 1e6, 150e3, 868.1e6, 12.0, 0.0371, 0.05);
        let got = scan(&x, 1e6, -400e3, 400e3);
        assert_eq!(got.len(), 1, "{got:?}");
        let k = &got[0];
        assert_eq!((k.sf, k.bw_hz, k.sync_word, k.header, k.crc_ok, k.inverted), (7, 125e3, Some(0x34), true, Some(true), false), "{k:?}");
        assert_eq!(k.payload, p);
        assert!((k.offset_hz - (150e3 + 868.1e6 * 12e-6)).abs() < 300.0, "{}", k.offset_hz);
        let w = k.lorawan.as_ref().unwrap();
        assert_eq!((w.mtype, w.dev_addr.as_deref(), w.network), ("data_up", Some("260B1234"), Some("ttn")));
    }

    #[test]
    fn meshtastic_long_fast_with_clock_error() {
        // SF11 at 250 kHz: 8 ms symbols, and a 15 ppm clock error moves them by a whole chip every 30 symbols
        let tx = Tx { sf: 11, bw: 250e3, cr: 1, sync_word: SYNC_MESHTASTIC, preamble: 16, crc: true, inverted: false };
        let p = lora_mac::mesh_packet(0xa1b2c3d4, 0x1234_5678, 3, "LongFast", 4, &lora_mac::user_payload(0xa1b2c3d4, "Balcony node", "BALC", 43));
        let fs = 4.56e6;
        let x = capture(&tx, &p, fs, -620e3, 869.525e6, -15.0, 0.05, 0.08);
        let got = scan(&x, fs, -1e6, 0.0);
        assert_eq!(got.len(), 1, "{got:?}");
        let k = &got[0];
        assert_eq!((k.sf, k.bw_hz, k.sync_word, k.crc_ok, k.ldro), (11, 250e3, Some(0x2b), Some(true), false), "{k:?}");
        let m = k.mesh.as_ref().unwrap();
        assert_eq!(m.user.as_ref().unwrap().long_name.as_deref(), Some("Balcony node"));
    }

    #[test]
    fn meshcore_repeater_on_a_narrow_channel() {
        // the EU/UK settings: 869.618 MHz, 62.5 kHz, SF8, 4/8; 15 ppm is a fifth of the channel here
        let tx = Tx { sf: 8, bw: 62.5e3, cr: 4, sync_word: SYNC_PRIVATE, preamble: 32, crc: true, inverted: false };
        let p = lora_mac::core_advert(0x0102_0304, 2, "Hilltop", (10.0, 20.0), 2);
        for (ppm, sigma) in [(15.0, 0.05), (-12.0, 0.4)] {
            let x = capture(&tx, &p, 2.4e6, 768e3, 869.618e6, ppm, 0.1, sigma);
            let got = scan(&x, 2.4e6, 300e3, 1.05e6);
            assert_eq!(got.len(), 1, "{got:?}");
            assert_eq!((got[0].sf, got[0].bw_hz, got[0].crc_ok), (8, 62.5e3, Some(true)));
            let node = got[0].core.as_ref().and_then(|c| c.node.as_ref()).expect("node");
            assert_eq!((&node.id[..], node.name.as_deref()), ("01020304", Some("Hilltop")));
        }
    }

    #[test]
    fn sf12_with_low_data_rate_optimisation() {
        let tx = Tx { sf: 12, bw: 125e3, cr: 4, sync_word: 0x12, preamble: 8, crc: true, inverted: false };
        let p = bytes(24, 3);
        let x = capture(&tx, &p, 500e3, 40e3, 868.3e6, 20.0, 0.1, 0.25);
        let got = scan(&x, 500e3, -200e3, 200e3);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].sf, got[0].ldro, got[0].crc_ok), (12, true, Some(true)), "{got:?}");
        assert_eq!(got[0].payload, p);
        assert!(got[0].mesh.is_none() && got[0].lorawan.is_none());
    }

    #[test]
    fn gateway_downlink_has_inverted_iq() {
        let tx = Tx { sf: 9, bw: 125e3, cr: 1, sync_word: SYNC_LORAWAN, preamble: 8, crc: false, inverted: true };
        let p = [0x60, 0x34, 0x12, 0x0b, 0x26, 0x20, 0x07, 0x00, 9, 8, 7, 6];
        let x = capture(&tx, &p, 1e6, -200e3, 869.525e6, -4.0, 0.02, 0.05);
        let got = scan(&x, 1e6, -450e3, 0.0);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].inverted && got[0].crc_ok.is_none());
        assert_eq!(got[0].lorawan.as_ref().map(|w| w.mtype), Some("data_down"));
    }

    #[test]
    fn two_channels_at_once() {
        let fs = 2e6;
        let a = Tx { sf: 7, bw: 125e3, cr: 1, sync_word: SYNC_LORAWAN, preamble: 8, crc: true, inverted: false };
        let b = Tx { sf: 9, bw: 125e3, cr: 2, sync_word: SYNC_LORAWAN, preamble: 8, crc: true, inverted: false };
        let (pa, pb) = (bytes(20, 1), bytes(12, 2));
        let mut x = vec![Complex32::default(); (0.25 * fs) as usize];
        a.add_to(&mut x, fs, 0.03, &pa, -100e3, 868.1e6, 5.0, 0.2);
        b.add_to(&mut x, fs, 0.02, &pb, 100e3, 868.3e6, 5.0, 0.2);
        Noise(Lcg(3)).add(&mut x, 0.05);
        let got = scan(&x, fs, -400e3, 400e3);
        let mut sfs: Vec<u8> = got.iter().filter(|p| p.crc_ok == Some(true)).map(|p| p.sf).collect();
        sfs.sort();
        assert_eq!(sfs, [7, 9], "{got:?}");
    }

    #[test]
    fn wide_channel_at_sf7() {
        let tx = Tx { sf: 7, bw: 500e3, cr: 1, sync_word: SYNC_LORAWAN, preamble: 8, crc: true, inverted: false };
        let p = bytes(30, 9);
        let x = capture(&tx, &p, 4e6, 600e3, 923.3e6, 8.0, 0.01, 0.05);
        let got = scan(&x, 4e6, 0.0, 1.5e6);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].bw_hz, got[0].crc_ok), (500e3, Some(true)));
    }

    #[test]
    fn fanet_in_europe_and_elsewhere() {
        let body = lora_mac::fanet_tracking(1, 10.0, 20.0, 1500.0, 10.0, -1.0, 90.0);
        let p = lora_mac::fanet_payload(0xDE, 0x2A3B, 1, &body);
        let europe = [(250e3, 868.2e6, 2.28e6, 18.0, 1, 0.1), (250e3, 868.2e6, 4.56e6, -20.0, 4, 0.05)];
        let elsewhere = [(500e3, 920.8e6, 20e6, 15.0, 1, 0.1), (125e3, 923.2e6, 2e6, -12.0, 4, 0.1)];
        for (bw, hz, fs, ppm, cr, sigma) in europe.into_iter().chain(elsewhere) {
            let tx = Tx { sf: 7, bw, cr, sync_word: SYNC_FANET, preamble: 8, crc: true, inverted: false };
            let x = capture(&tx, &p, fs, 0.2 * fs, hz, ppm, 0.01, sigma);
            let got = scan(&x, fs, 0.2 * fs - 400e3, 0.2 * fs + 400e3);
            assert_eq!(got.len(), 1, "{got:?}");
            let q = &got[0];
            assert_eq!((q.sync_word, q.bw_hz, q.crc_ok), (Some(SYNC_FANET), bw, Some(true)));
            let f = q.fanet.as_ref().expect("fanet");
            assert_eq!((&f.address[..], f.kind, f.category, f.alt_m), ("DE:2A3B", "tracking", Some("paraglider"), Some(1500.0)));
            assert!(q.lorawan.is_none() && q.mesh.is_none() && q.core.is_none() && q.aprs.is_none());
        }
    }

    #[test]
    fn only_its_sync_word_makes_it_fanet() {
        let kinds = |sync_word: u8, inverted: bool, p: &[u8]| {
            let tx = Tx { sf: 7, bw: 250e3, cr: 1, sync_word, preamble: 8, crc: true, inverted };
            let got = scan(&capture(&tx, p, 2e6, 200e3, 868.2e6, 5.0, 0.01, 0.03), 2e6, -200e3, 600e3);
            assert_eq!(got.len(), 1);
            [got[0].fanet.is_some(), got[0].lorawan.is_some(), got[0].mesh.is_some(), got[0].core.is_some(), got[0].aprs.is_some()]
        };
        let fanet = lora_mac::fanet_payload(0xDE, 0x2A3B, 1, &lora_mac::fanet_tracking(1, 10.0, 20.0, 1500.0, 10.0, -1.0, 90.0));
        assert_eq!(kinds(SYNC_FANET, false, &fanet), [true, false, false, false, false]);
        assert_eq!(kinds(SYNC_FANET, true, &fanet), [false; 5]);
        assert_eq!(kinds(SYNC_PRIVATE, false, &fanet), [false; 5]);
        assert!(!kinds(SYNC_MESHTASTIC, false, &fanet)[0] && !kinds(SYNC_LORAWAN, false, &fanet)[0]);
        // what the others send with it stays theirs
        let mesh = lora_mac::mesh_packet(0xa1b2c3d4, 7, 3, "LongFast", 67, &lora_mac::battery_payload(87, 4.02));
        assert_eq!(kinds(SYNC_FANET, false, &mesh), [false, false, true, false, false]);
        assert_eq!(kinds(SYNC_FANET, false, &lora_mac::aprs_payload("N0CALL-7>APLRT1:>hello")), [false, false, false, false, true]);
        assert_eq!(kinds(SYNC_FANET, false, &bytes(30, 9))[1..], [false; 4]);
    }

    #[test]
    fn demo_paraglider_and_its_neighbours() {
        // the app's captures of the demo, and a piece of its monitor, with ADS-L and LoRa's others in them
        let (fs, centre) = (2.4e6, 868.9e6);
        for (t0, seconds, tracks, others) in [(21.9, 1.5, 1, 0), (23.9, 1.5, 0, 1), (30.0, 6.0, 1, 1)] {
            let mut x = vec![Complex32::default(); (fs * seconds) as usize];
            Noise(Lcg(4)).add(&mut x, 0.02);
            add_demo(&mut x, fs, centre, t0, (10.0, 20.0));
            add_fanet_demo(&mut x, fs, centre, t0, 10.0, 20.0);
            crate::adsl::add_demo(&mut x, fs, centre, t0, 10.0, 20.0);
            let got = scan(&x, fs, -1.1e6, 1.1e6);
            let fanet: Vec<&Fanet> = got.iter().filter_map(|p| p.fanet.as_ref()).collect();
            let of = |kind: &str| fanet.iter().filter(|f| f.kind == kind).count();
            assert_eq!((of("tracking"), of("name") + of("service")), (tracks, others), "{t0}: {fanet:?}");
            assert!(fanet.iter().filter_map(|f| f.lat.zip(f.lon)).all(|(a, o)| (a - 10.0).abs() < 0.1 && (o - 20.0).abs() < 0.1));
            // and it does not get in the way of ADS-L
            let r = crate::adsl::scan(&x, fs, centre).unwrap();
            assert_eq!((r.aircraft.len(), r.packets, r.other), (4, (4.0 * seconds) as u32, 0), "{t0}");
        }
    }

    #[test]
    fn strong_bursts_are_cut_out_and_a_weak_packet_among_them_is_not() {
        let (fs, center, hz) = (2e6, 868.5e6, 868.2e6);
        // four aircraft on ADS-L for 3 s, twelve bursts of 5 ms
        let mut x = vec![Complex32::default(); (3.0 * fs) as usize];
        crate::adsl::add_demo(&mut x, fs, center, 0.0, 10.0, 20.0);
        Noise(Lcg(31)).add(&mut x, 0.02);
        let look = |x: &[Complex32]| bursts(x.len(), fs, -0.45 * fs, 0.45 * fs, &[], &|at, out: &mut [Complex32]| out.copy_from_slice(&x[at..at + out.len()]));
        let found = look(&x);
        assert!(!found.is_empty() && found.iter().all(|b| b.whole && b.end - b.start < (0.05 * fs) as usize), "{found:?}");
        // a packet 5 dB under the noise on the aircraft's channel, right after a burst of theirs
        let tx = Tx { sf: 10, bw: 125e3, cr: 1, sync_word: 0x12, preamble: 8, crc: true, inverted: false };
        let payload = bytes(12, 32);
        tx.add_to(&mut x, fs, 0.72, &payload, hz - center, hz, 4.0, 0.02 * (2.0 * 0.32 * 125e3 / fs).sqrt() as f32);
        let on_it = |b: &Burst| (b.offset_hz - (hz - center)).abs() < 60e3 && b.start < (0.72 * fs) as usize && b.end > (0.8 * fs) as usize;
        assert!(look(&x).iter().any(|b| on_it(b) && !b.whole));
        let p = scan(&x, fs, -0.45 * fs, 0.45 * fs);
        assert!(p.iter().any(|p| p.crc_ok == Some(true) && p.payload == payload), "{p:?}");
    }

    #[test]
    fn noise_has_no_packets() {
        let mut x = vec![Complex32::default(); 500_000];
        Noise(Lcg(11)).add(&mut x, 0.1);
        assert!(scan(&x, 1e6, -450e3, 450e3).is_empty());
    }

    #[test]
    fn demo_capture_holds_a_node() {
        // a 1.5 s capture centred on the node's channel, 0.1 s before its packet
        let cs8 = synth_demo(4.56e6, 869.525e6, 23.9, 1.5, (10.0, 20.0), 1);
        let x = crate::filter::cs8_to_complex(&cs8);
        let got = scan(&x, 4.56e6, -300e3, 300e3);
        let names: Vec<&str> = got.iter().filter_map(|p| p.mesh.as_ref()?.user.as_ref()?.long_name.as_deref()).collect();
        assert_eq!(names, ["SDRetriever demo"], "{got:?}");
    }

    #[test]
    fn demo_repeater_beside_a_remote() {
        // the capture the app makes of the gate remote on 433.92 MHz, with the repeater's advert in it
        let (fs, centre) = (4.56e6, 433.8e6);
        let mut x = crate::filter::cs8_to_complex(&crate::ism::synth_remote(fs, 433.92e6 - centre, 8.8, 1.5, 3));
        add_demo(&mut x, fs, centre, 4.4, (10.0, 20.0));
        let got = scan(&x, fs, -350e3, 480e3);
        let names: Vec<&str> = got.iter().filter_map(|p| p.core.as_ref()?.node.as_ref()?.name.as_deref()).collect();
        assert_eq!((names.as_slice(), got.len()), (&["Demo repeater"][..], 1), "{got:?}");
    }

    #[test]
    fn demo_texts_and_places() {
        // the fourth packets of the two Meshtastic nodes, and the third on the MeshCore repeater's channel
        let near = |lat: Option<f64>, lon: Option<f64>| (lat.unwrap() - 10.0).abs() < 0.1 && (lon.unwrap() - 20.0).abs() < 0.1;
        let hear = |centre: f64, t0: f64| scan(&crate::filter::cs8_to_complex(&synth_demo(1e6, centre, t0, 1.5, (10.0, 20.0), 1)), 1e6, -400e3, 400e3);
        let (a, b) = (hear(869.525e6, 35.9), hear(869.525e6, 41.9));
        assert_eq!(a.iter().find_map(|p| p.mesh.as_ref()?.text.as_deref()), Some("Hello from the demo"), "{a:?}");
        let m = b.iter().find_map(|p| p.mesh.as_ref()).expect("position");
        assert!(near(m.lat, m.lon) && m.precision_m.is_some_and(|p| (364.0..366.0).contains(&p)), "{m:?}");
        let c = hear(433.65e6, 22.4);
        assert_eq!(c.iter().find_map(|p| p.core.as_ref()?.text.as_deref()), Some("Demo hiker: nice view from up here"), "{c:?}");
    }

    #[test]
    fn demo_weather_station_on_lora_aprs() {
        let fs = 1e6;
        let mut x = vec![Complex32::default(); (5.5 * fs) as usize];
        Noise(Lcg(4)).add(&mut x, 0.02);
        add_demo(&mut x, fs, 433.775e6 - 200e3, 12.95, (10.0, 20.0));
        // its own channel: the repeater 125 kHz below is on at the same time
        let got = scan(&x, fs, 130e3, 350e3);
        let a = got.iter().find_map(|p| p.aprs.as_ref()).expect("packet");
        assert_eq!((a.call.as_str(), a.kind, a.comment.as_str()), ("DEMOWX-13", "weather", "LoRa demo"));
        // it is on the air for so long, and a piece of the monitor may end in the middle: the header says so
        let cut = scan(&x[..(2.5 * fs) as usize], fs, 130e3, 350e3);
        assert_eq!(cut.iter().map(|p| (p.header, p.has_crc, p.crc_ok)).collect::<Vec<_>>(), [(true, true, None)]);
    }

    /// Decoding against SNR in the channel, clock error and coding rate (`cargo test --release -- --ignored`).
    #[test]
    #[ignore]
    fn sensitivity() {
        let mut seed = 1u64;
        for (sf, bw, pre) in [(7u8, 125e3, 8usize), (9, 125e3, 8), (11, 250e3, 16), (12, 125e3, 8)] {
            let fs = 4.0 * bw;
            for snr_db in [10.0f32, 0.0, -5.0, -10.0, -15.0] {
                let mut ok = 0;
                let mut hdr = 0;
                let trials = 6;
                for t in 0..trials {
                    seed += 1;
                    let ppm = [-18.0, -7.0, 0.0, 5.0, 12.0, 20.0][t % 6];
                    let tx = Tx { sf, bw, cr: 1 + (t % 4) as u8, sync_word: 0x34, preamble: pre, crc: true, inverted: false };
                    let p: Vec<u8> = (0..24).map(|i| (i as u64 * 37 + seed) as u8).collect();
                    let lead = 0.01 + (seed % 97) as f64 * 1e-4 + 0.37 / fs;
                    let len = ((lead * 2.0 + tx.airtime(&p)) * fs) as usize;
                    let mut x = vec![Complex32::default(); len];
                    tx.add_to(&mut x, fs, lead, &p, 0.0, 868.3e6, ppm, 1.0);
                    // in-band SNR: signal power 1, noise σ² per component spread over fs
                    let sigma = (fs as f32 / bw as f32 / 10f32.powf(snr_db / 10.0) / 2.0).sqrt();
                    let mut r = Lcg(seed * 7919);
                    for v in x.iter_mut() { *v += Complex32::new(r.gauss(), r.gauss()) * sigma; }
                    let got = scan(&x, fs, -0.45 * fs, 0.45 * fs);
                    if got.iter().any(|k| k.header) { hdr += 1; }
                    if got.iter().any(|k| k.crc_ok == Some(true) && k.payload == p) { ok += 1; }
                }
                eprintln!("sf{sf} bw{} snr {snr_db:>4}: header {hdr}/{trials} crc {ok}/{trials}", bw / 1e3);
            }
        }
    }
}
