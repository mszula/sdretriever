//! VDL Mode 2 (ICAO Annex 10 vol. III, 136.725–136.975 MHz in Europe): aircraft and ground stations exchanging
//! data link messages, ACARS among them. D8PSK at 10 500 symbols/s; a burst is a 16-symbol preamble, a 25-bit
//! header (3 reserved bits, the data length in bits written backwards, 5 bits of FEC), then the data in octets
//! split over Reed–Solomon (255,249) blocks with their parity interleaved after them; everything after the
//! preamble is scrambled (LFSR x^15 + x + 1, seeded 0x6959). The data holds AVLC frames (HDLC with bit stuffing and
//! a CRC-16): destination and source addresses (24 bits plus a type: aircraft or ground station), a control octet
//! and, for ACARS, FF FF 01 and the ACARS message (registration, label, flight, text). Constants and procedures as
//! dumpvdl2 and libacars use them; the RS parity is checked where a block carries all six octets.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::acars::{self, Acars};
use crate::constellation::{self, Constellation};
use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;

pub const SYMBOL_RATE: f64 = 10_500.0;
const SPS: usize = 10;
const FS_V: f64 = SYMBOL_RATE * SPS as f64;
/// The preamble's phases, in quarter turns of π/4.
const PREAMBLE: [i32; 16] = [0, 3, -3, 1, 1, 2, 0, 4, -3, 4, -2, 3, 1, -2, -3, 0];
/// Phase change (in π/4) to three bits, Gray coded.
const GRAY: [u8; 8] = [0, 1, 3, 2, 6, 7, 5, 4];
const LFSR_IV: u16 = 0x6959;
const HEADER_LEN: usize = 25;
const H: [u32; 5] = [
    0b0000000011111111111110000,
    0b0011111100001111111101000,
    0b1100011100110000111100100,
    0b1101101101010011001100010,
    0b0110100111100101010100001,
];
const SYNDTABLE: [u32; 32] = [
    0b0000000000000000000000000,
    0b0000000000000000000000001,
    0b0000000000000000000000010,
    0b0100000000000000000000100,
    0b0000000000000000000000100,
    0b0100000000000000000000010,
    0b1000000000000000000000000,
    0b0100000000000000000000000,
    0b0000000000000000000001000,
    0b0010000000000000000000000,
    0b0001000000000000000000000,
    0b0000100000000000000000000,
    0b0000010000000000000000000,
    0b1000100000000000000000000,
    0b0000001000000000000000000,
    0b0000000100000000000000000,
    0b0000000000000000000010000,
    0b0000000010000000000000000,
    0b0100000000100000000000000,
    0b0000000001000000000000000,
    0b0100000001000000000000000,
    0b0000000000100000000000000,
    0b0000000000010000000000000,
    0b1000000010000000000000000,
    0b0000000000001000000000000,
    0b0000000000000100000000000,
    0b0000000000000010000000000,
    0b0000000000000001000000000,
    0b0000000000000000100000000,
    0b0000000000000000010000000,
    0b0000000000000000001000000,
    0b0000000000000000000100000,
];
const RS_N: usize = 255;
const RS_K: usize = 249;

fn reverse(v: u32, n: u32) -> u32 {
    (0..n).fold(0, |r, i| r | (((v >> i) & 1) << (n - 1 - i)))
}

fn parity32(v: u32) -> u32 {
    v.count_ones() & 1
}

/// The header with one error corrected (as dumpvdl2's table allows); None if the reserved bits stay set.
fn decode_header(mut r: u32) -> Option<u32> {
    r &= (1 << 22) - 1; // the reserved symbol is zeros
    let syn = H.iter().enumerate().fold(0u32, |s, (i, h)| s | (parity32(r & h) << (4 - i)));
    r ^= SYNDTABLE[syn as usize];
    if r >> 22 != 0 {
        return None;
    }
    Some(reverse((r >> 5) & ((1 << 17) - 1), 17))
}

fn header_for(len_bits: u32) -> u32 {
    let data = reverse(len_bits, 17) << 5;
    let fec = H.iter().enumerate().fold(0u32, |s, (i, h)| s | (parity32(data & h & !0x1F) << (4 - i)));
    data | fec
}

fn fec_octets(len: usize) -> usize {
    match len {
        0..=2 => 0,
        3..=30 => 2,
        31..=67 => 4,
        _ => 6,
    }
}

#[cfg(test)]
/// Spread `input` over `rows` rows column by column, from column `offset`, the last row only `len % fill` long.
fn deinterleave_into(input: &[u8], rows: usize, fill: usize, offset: usize, out: &mut [[u8; RS_N]]) {
    let mut last = input.len() % fill;
    if last == 0 {
        last = fill;
    }
    last += offset;
    let (mut row, mut col) = (0usize, offset);
    for &b in input {
        if row == rows - 1 && col >= last {
            out[row][col] = 0;
            row = 0;
            col += 1;
        }
        out[row][col] = b;
        row += 1;
        if row == rows {
            row = 0;
            col += 1;
        }
    }
}

/// The inverse: the order deinterleave_into reads.
fn interleave_from(rows: usize, len: usize, fill: usize, offset: usize, table: &[[u8; RS_N]]) -> Vec<u8> {
    let mut last = len % fill;
    if last == 0 {
        last = fill;
    }
    last += offset;
    let (mut row, mut col) = (0usize, offset);
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        if row == rows - 1 && col >= last {
            row = 0;
            col += 1;
        }
        out.push(table[row][col]);
        row += 1;
        if row == rows {
            row = 0;
            col += 1;
        }
    }
    out
}

// ---------- Reed–Solomon (255,249) over GF(2^8) with x^8 + x^7 + x^2 + x + 1, roots α^120…α^125 ----------

struct Gf {
    exp: [u8; 512],
    log: [u8; 256],
}

impl Gf {
    fn new() -> Self {
        let (mut exp, mut log) = ([0u8; 512], [0u8; 256]);
        let mut x = 1u16;
        for i in 0..255 {
            exp[i] = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if x & 0x100 != 0 {
                x ^= 0x187;
            }
        }
        for i in 255..512 {
            exp[i] = exp[i - 255];
        }
        Self { exp, log }
    }

    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 { 0 } else { self.exp[self.log[a as usize] as usize + self.log[b as usize] as usize] }
    }

    /// Parity of a 249-octet block (the generator's roots α^120…α^125; first octet the highest power).
    fn parity(&self, data: &[u8]) -> [u8; 6] {
        let mut g = vec![1u8];
        for i in 0..6 {
            let root = self.exp[120 + i];
            let mut ng = vec![0u8; g.len() + 1];
            for (j, &c) in g.iter().enumerate() {
                ng[j] ^= c;
                ng[j + 1] ^= self.mul(c, root);
            }
            g = ng;
        }
        let mut r = [0u8; 6];
        for &d in data {
            let f = d ^ r[0];
            for j in 0..5 {
                r[j] = r[j + 1] ^ self.mul(f, g[j + 1]);
            }
            r[5] = self.mul(f, g[6]);
        }
        r
    }

    fn inv(&self, a: u8) -> u8 {
        self.exp[255 - self.log[a as usize] as usize]
    }

    fn pow_alpha(&self, e: i64) -> u8 {
        self.exp[e.rem_euclid(255) as usize]
    }

    fn eval(&self, p: &[u8], x: u8) -> u8 {
        // p[0] + p[1]·x + p[2]·x² …
        p.iter().rev().fold(0u8, |acc, &c| self.mul(acc, x) ^ c)
    }

    /// Errors-and-erasures decoding (Berlekamp–Massey from the erasure locator, Chien, Forney). `erased`: indices
    /// whose value is unknown (punctured parity). Returns how many octets it changed, or None if beyond repair.
    fn correct(&self, block: &mut [u8; RS_N], erased: &[usize]) -> Option<usize> {
        const T2: usize = 6;
        let deg = |j: usize| (RS_N - 1 - j) as i64;
        let syn: Vec<u8> = (0..T2).map(|i| {
            let a = self.exp[120 + i];
            block.iter().fold(0u8, |s, &c| self.mul(s, a) ^ c)
        }).collect();
        if syn.iter().all(|&v| v == 0) {
            return Some(0);
        }
        if erased.len() > T2 {
            return None;
        }
        // erasure locator Γ(x) = Π (1 + X_j x)
        let mut lambda = vec![1u8];
        for &j in erased {
            let xj = self.pow_alpha(deg(j));
            let mut n = vec![0u8; lambda.len() + 1];
            for (k, &c) in lambda.iter().enumerate() {
                n[k] ^= c;
                n[k + 1] ^= self.mul(c, xj);
            }
            lambda = n;
        }
        let rho = erased.len();
        let mut b = lambda.clone();
        let mut l = rho;
        for r in rho + 1..=T2 {
            let mut delta = 0u8;
            for (i, &c) in lambda.iter().enumerate() {
                if r - 1 >= i {
                    delta ^= self.mul(c, syn[r - 1 - i]);
                }
            }
            let mut xb = vec![0u8];
            xb.extend_from_slice(&b);
            if delta == 0 {
                b = xb;
                continue;
            }
            let mut t = lambda.clone();
            t.resize(t.len().max(xb.len()), 0);
            for (k, &c) in xb.iter().enumerate() {
                t[k] ^= self.mul(delta, c);
            }
            if 2 * l <= r + rho - 1 {
                let di = self.inv(delta);
                b = lambda.iter().map(|&c| self.mul(di, c)).collect();
                l = r + rho - l;
            } else {
                b = xb;
            }
            lambda = t;
        }
        while lambda.len() > 1 && *lambda.last().unwrap() == 0 {
            lambda.pop();
        }
        let nroots = lambda.len() - 1;
        // Chien search over the positions, Forney for the values
        let mut omega = vec![0u8; T2];
        for (i, &sv) in syn.iter().enumerate() {
            for (k, &c) in lambda.iter().enumerate() {
                if i + k < T2 {
                    omega[i + k] ^= self.mul(sv, c);
                }
            }
        }
        let dlambda: Vec<u8> = (1..lambda.len()).map(|i| if i % 2 == 1 { lambda[i] } else { 0 }).collect();
        let mut fixes = Vec::new();
        for j in 0..RS_N {
            let xinv = self.pow_alpha(-deg(j));
            if self.eval(&lambda, xinv) != 0 {
                continue;
            }
            let den = self.eval(&dlambda, xinv);
            if den == 0 {
                return None;
            }
            let num = self.mul(self.eval(&omega, xinv), self.pow_alpha(deg(j) * (1 - 120)));
            fixes.push((j, self.mul(num, self.inv(den))));
        }
        if fixes.len() != nroots {
            return None;
        }
        for &(j, v) in &fixes {
            block[j] ^= v;
        }
        self.syndromes_zero(block).then_some(fixes.iter().filter(|f| f.1 != 0).count())
    }

    fn syndromes_zero(&self, block: &[u8; RS_N]) -> bool {
        (0..6).all(|i| {
            let a = self.exp[120 + i];
            block.iter().fold(0u8, |s, &c| self.mul(s, a) ^ c) == 0
        })
    }
}

// ---------- AVLC and ACARS ----------

/// CRC-16/X.25 run without the final inversion: a frame with its FCS leaves 0xF0B8.
pub fn crc_x25(d: &[u8], init: u16) -> u16 {
    let mut c = init;
    for &b in d {
        c ^= b as u16;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0x8408 } else { c >> 1 };
        }
    }
    c
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Address {
    pub addr: u32,
    /// 1 aircraft, 4 or 5 ground station, 7 all stations.
    pub kind: u8,
}

fn address(b: &[u8]) -> Address {
    let v = (b[0] as u32 >> 1) | ((b[1] as u32) << 6) | ((b[2] as u32) << 13) | (((b[3] & 0xFE) as u32) << 20);
    let r = reverse(v & ((1 << 28) - 1), 28);
    Address { addr: r & 0xFF_FFFF, kind: ((r >> 24) & 7) as u8 }
}

fn address_bytes(a: Address, last: bool) -> [u8; 4] {
    let r = reverse((a.kind as u32) << 24 | a.addr, 28);
    [((r & 0x7F) << 1) as u8, (((r >> 7) & 0x7F) << 1) as u8, (((r >> 14) & 0x7F) << 1) as u8, ((((r >> 21) & 0x7F) << 1) | last as u32) as u8]
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Frame {
    pub src: Address,
    pub dst: Address,
    /// I (information), S (supervisory) or U (unnumbered: UI, XID…).
    pub kind: &'static str,
    pub acars: Option<Acars>,
    /// Payload octets that were not ACARS (X.25 / ATN).
    pub other_len: usize,
}

fn avlc(f: &[u8]) -> Option<Frame> {
    if f.len() < 11 || crc_x25(f, 0xFFFF) != 0xF0B8 {
        return None;
    }
    let f = &f[..f.len() - 2];
    let (dst, src) = (address(&f[0..4]), address(&f[4..8]));
    let lcf = f[8];
    let kind = if lcf & 1 == 0 { "I" } else if lcf & 3 == 1 { "S" } else { "U" };
    let payload = &f[9..];
    let ac = (kind == "I" && payload.len() > 3 && payload[..3] == [0xFF, 0xFF, 0x01]).then(|| acars::parse(&payload[3..])).flatten();
    Some(Frame { src, dst, kind, other_len: if ac.is_some() { 0 } else { payload.len() }, acars: ac })
}

/// AVLC frames in a burst's data: each ends with a flag (the first starts right at the data's start, with no flag
/// before it), stuffed zeros removed, octets LSB first.
fn hdlc_frames(bits: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let (mut ones, mut cur, mut acc, mut n, mut inside) = (0u32, Vec::new(), 0u8, 0u32, true);
    let mut pattern = 0u8;
    for &b in bits {
        pattern = (pattern >> 1) | (b << 7);
        if pattern == 0x7E {
            // the flag's first seven bits went into the frame: a whole frame leaves exactly 7
            if inside && n == 7 && cur.len() >= 11 {
                out.push(std::mem::take(&mut cur));
            }
            cur.clear();
            (acc, n, inside, ones) = (0, 0, true, 0);
            continue;
        }
        if b == 1 {
            ones += 1;
            if ones > 6 {
                inside = false;
            }
        } else {
            if ones == 5 {
                ones = 0;
                continue;
            }
            ones = 0;
        }
        if inside {
            acc = (acc >> 1) | (b << 7);
            n += 1;
            if n == 8 {
                cur.push(acc);
                (acc, n) = (0, 0);
            }
        }
    }
    out
}

// ---------- receiver ----------

#[derive(Clone, Debug, Serialize)]
pub struct Burst {
    pub t: f64,
    pub channel_hz: f64,
    pub bits: u32,
    pub rs_checked: u32,
    pub rs_ok: u32,
    pub frames: Vec<Frame>,
    /// The burst's symbols on D8PSK's eight phases, where the carrier loop turned them.
    #[serde(skip)]
    pub points: Vec<Complex32>,
}

/// One VDL2 channel: IQ at `fs`, the channel `offset_hz` from the centre; bursts out.
pub struct Channel {
    pub offset_hz: f64,
    mixer: Mixer,
    stages: Vec<ComplexDecimator>,
    chan: ComplexDecimator,
    rate_in: f64,
    /// Linear interpolation to 10 samples a symbol: position in input samples of the next output.
    pos: f64,
    prev_in: Complex32,
    x: Vec<Complex32>,
    base: u64,
    noise: f32,
    /// Absolute sample where the search goes on (past decoded bursts and looked-at samples).
    scan_from: u64,
    gf: Gf,
    fs: f64,
    tmp: Vec<Complex32>,
    tmp2: Vec<Complex32>,
}

impl Channel {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        // down to the first rate ≥ 105 kS/s a whole divisor allows, then the channel filter (±9 kHz)
        let mut d = (fs / FS_V).floor().max(1.0) as usize;
        while d > 1 && (fs / d as f64) < FS_V {
            d -= 1;
        }
        let mut stages = Vec::new();
        let (mut left, mut rate) = (d, fs);
        while left > 1 {
            let k = (2..=10).rev().find(|k| left % k == 0).unwrap_or(left);
            let out = rate / k as f64;
            stages.push(ComplexDecimator::new(lowpass(8 * k + 1, out * 0.42, rate), k));
            rate = out;
            left /= k;
        }
        Self {
            offset_hz,
            mixer: Mixer::new(offset_hz, fs),
            stages,
            // the burst's spectrum reaches ±8.4 kHz (raised cosine, α 0.6): pass it whole, stop the channels 25 kHz away
            chan: ComplexDecimator::new(lowpass(((rate / 1500.0) as usize) | 1, 12_000.0, rate), 1),
            rate_in: rate,
            pos: 0.0,
            prev_in: Complex32::default(),
            x: Vec::new(),
            base: 0,
            noise: 0.0,
            scan_from: 0,
            gf: Gf::new(),
            fs,
            tmp: Vec::new(),
            tmp2: Vec::new(),
        }
    }

    pub fn push(&mut self, iq: &[Complex32]) -> Vec<Burst> {
        self.tmp.clear();
        self.tmp.extend_from_slice(iq);
        self.mixer.process(&mut self.tmp);
        for st in self.stages.iter_mut() {
            self.tmp2.clear();
            st.process(&self.tmp, &mut self.tmp2);
            std::mem::swap(&mut self.tmp, &mut self.tmp2);
        }
        self.tmp2.clear();
        self.chan.process(&self.tmp, &mut self.tmp2);
        // to 105 kS/s
        let step = self.rate_in / FS_V;
        for &v in &self.tmp2 {
            while self.pos < 1.0 {
                let f = self.pos as f32;
                self.x.push(self.prev_in * (1.0 - f) + v * f);
                self.pos += step;
            }
            self.pos -= 1.0;
            self.prev_in = v;
        }
        self.scan()
    }

    fn scan(&mut self) -> Vec<Burst> {
        let mut out = Vec::new();
        // the longest burst: header plus 0x3FFF bits of data and their parity, in symbols
        let longest = SPS * (16 + (HEADER_LEN + 0x3FFF + 8 * 6 * 9) / 3 + 2);
        let mut i = self.scan_from.saturating_sub(self.base) as usize;
        while i + 16 * SPS < self.x.len() {
            let p = self.x[i].norm_sqr();
            // a slow floor estimate from the quiet samples
            if self.noise == 0.0 {
                self.noise = p.max(1e-12);
            } else if p < 4.0 * self.noise {
                self.noise += 0.001 * (p - self.noise);
            }
            if p < 8.0 * self.noise {
                i += 1;
                continue;
            }
            let Some((score, w)) = self.preamble_at(i) else {
                i += 1;
                continue;
            };
            if score < 0.85 {
                i += 1;
                continue;
            }
            // the best sample within half a symbol
            let (mut at, mut best, mut omega) = (i, score, w);
            for j in i + 1..(i + SPS / 2).min(self.x.len() - 16 * SPS) {
                if let Some((s, w2)) = self.preamble_at(j) {
                    if s > best {
                        (at, best, omega) = (j, s, w2);
                    }
                }
            }
            // a header that does not decode means a false sync (noise, or a window half over a burst's start);
            // a header not in yet, or a burst not over yet, means waiting for more samples
            let need = match self.header_needs(at, omega) {
                None => break,
                Some(None) => {
                    i += 1;
                    continue;
                }
                Some(Some(n)) => n,
            };
            if at + need > self.x.len() {
                break;
            }
            match self.decode(at, omega) {
                Some(b) => {
                    out.push(b);
                    i = at + need;
                }
                None => i += 1,
            }
        }
        self.scan_from = self.base + i as u64;
        // keep the tail that may hold a burst still coming in
        let keep = longest + 16 * SPS;
        if self.x.len() > keep {
            let cut = (self.x.len() - keep).min(i);
            self.x.drain(..cut);
            self.base += cut as u64;
        }
        out
    }

    /// Differential correlation with the preamble at sample `i`: (score 0–1, phase turn a symbol from tuning error).
    fn preamble_at(&self, i: usize) -> Option<(f32, f32)> {
        let mut c = Complex32::default();
        let mut mag = 0f32;
        for k in 1..16 {
            let z = self.x[i + k * SPS] * self.x[i + (k - 1) * SPS].conj();
            let d = (PREAMBLE[k] - PREAMBLE[k - 1]) as f32 * std::f32::consts::FRAC_PI_4;
            c += z * Complex32::from_polar(1.0, -d);
            mag += z.norm();
        }
        (mag > 0.0).then(|| (c.norm() / mag, c.arg()))
    }

    /// Bits of symbols `from`..`from + count` after the sync at `at`. Coherent: the carrier phase is taken from the
    /// whole preamble (its phases are known) and then followed symbol by symbol from the decisions (a phase-locked
    /// loop with the preamble's frequency error); the bits come from the change between decided phases, as D8PSK
    /// encodes them. Differential detection would double the phase noise.
    fn symbols(&self, at: usize, omega: f32, from: usize, count: usize) -> Option<Vec<u8>> {
        if at + (from + count) * SPS >= self.x.len() {
            return None;
        }
        let q = std::f32::consts::FRAC_PI_4;
        // the carrier at the last preamble symbol: every preamble symbol moved there with the known phases
        let mut acc = Complex32::default();
        for k in 0..16 {
            let rot = PREAMBLE[k] as f32 * q + omega * (k as f32 - 15.0);
            acc += self.x[at + k * SPS] * Complex32::from_polar(1.0, -rot);
        }
        let mut phase = acc.arg() + PREAMBLE[15] as f32 * q;
        let mut freq = omega;
        let mut prev = PREAMBLE[15].rem_euclid(8);
        let mut bits = Vec::with_capacity(3 * count);
        for k in 16..from + count {
            phase += freq;
            let y = self.x[at + k * SPS] * Complex32::from_polar(1.0, -phase);
            let m = ((y.arg() / q).round() as i32).rem_euclid(8);
            let err = (y * Complex32::from_polar(1.0, -(m as f32) * q)).arg();
            phase += 0.15 * err;
            freq += 0.004 * err;
            if k >= from {
                let g = GRAY[(m - prev).rem_euclid(8) as usize];
                bits.extend([(g >> 2) & 1, (g >> 1) & 1, g & 1]);
            }
            prev = m;
        }
        Some(bits)
    }

    /// Samples a burst needs from its sync: None while its header is not in yet, Some(None) for a header that
    /// does not decode (or claims too much).
    fn header_needs(&self, at: usize, omega: f32) -> Option<Option<usize>> {
        let mut bits = self.symbols(at, omega, 16, 9)?;
        let mut lfsr = LFSR_IV;
        descramble(&mut bits, &mut lfsr);
        let h = bits[..HEADER_LEN].iter().fold(0u32, |a, &b| (a << 1) | b as u32);
        Some(decode_header(h).map(|v| v as usize).filter(|&l| l > 0 && l <= 0x3FFF).map(|len| {
            let octets = len.div_ceil(8);
            let fec = (octets / RS_K) * 6 + fec_octets(octets % RS_K);
            SPS * (16 + (HEADER_LEN + 8 * (octets + fec)).div_ceil(3) + 1)
        }))
    }

    /// Coherent decisions for symbols 16.. (the preamble's last phase before them), with each one's phase error and
    /// the runner-up decision (the neighbouring point on the side the error leans to).
    /// Each symbol's nearest phase (eighths of a turn), how far it was from it, the next nearest, and the symbol as the
    /// carrier loop turned it.
    fn decisions(&self, at: usize, omega: f32, count: usize) -> Option<(Vec<i32>, Vec<f32>, Vec<i32>, Vec<Complex32>)> {
        if at + (16 + count) * SPS >= self.x.len() {
            return None;
        }
        let q = std::f32::consts::FRAC_PI_4;
        let mut acc = Complex32::default();
        for k in 0..16 {
            let rot = PREAMBLE[k] as f32 * q + omega * (k as f32 - 15.0);
            acc += self.x[at + k * SPS] * Complex32::from_polar(1.0, -rot);
        }
        let mut phase = acc.arg() + PREAMBLE[15] as f32 * q;
        let mut freq = omega;
        let (mut m, mut e, mut alt) = (Vec::with_capacity(count), Vec::with_capacity(count), Vec::with_capacity(count));
        let mut points = Vec::with_capacity(count);
        for k in 16..16 + count {
            phase += freq;
            let y = self.x[at + k * SPS] * Complex32::from_polar(1.0, -phase);
            let d = ((y.arg() / q).round() as i32).rem_euclid(8);
            let err = (y * Complex32::from_polar(1.0, -(d as f32) * q)).arg();
            phase += 0.15 * err;
            freq += 0.004 * err;
            m.push(d);
            e.push(err.abs());
            alt.push((d + if err >= 0.0 { 1 } else { -1 }).rem_euclid(8));
            points.push(y);
        }
        Some((m, e, alt, points))
    }

    /// Descrambled bits from decisions (D8PSK: the change of phase carries three bits, Gray coded).
    fn bits_of(m: &[i32]) -> Vec<u8> {
        let mut prev = PREAMBLE[15].rem_euclid(8);
        let mut bits = Vec::with_capacity(3 * m.len());
        for &d in m {
            let g = GRAY[(d - prev).rem_euclid(8) as usize];
            bits.extend([(g >> 2) & 1, (g >> 1) & 1, g & 1]);
            prev = d;
        }
        let mut lfsr = LFSR_IV;
        descramble(&mut bits, &mut lfsr);
        bits
    }

    fn decode(&self, at: usize, omega: f32) -> Option<Burst> {
        let (m0, _, _, _) = self.decisions(at, omega, 9)?;
        let hb = Self::bits_of(&m0);
        let h = hb[..HEADER_LEN].iter().fold(0u32, |a, &b| (a << 1) | b as u32);
        let len = decode_header(h)? as usize;
        if len == 0 || len > 0x3FFF {
            return None;
        }
        let octets = len.div_ceil(8);
        let full = octets / RS_K;
        let last = octets % RS_K;
        let blocks = full + (last > 0) as usize;
        let last_len = if last == 0 { RS_K } else { last };
        let fec = full * 6 + fec_octets(last);
        let fec_rows = if fec_octets(last_len) == 0 { blocks - 1 } else { blocks };
        let nsym = (HEADER_LEN + 8 * (octets + fec)).div_ceil(3);
        let (m, err, alt, points) = self.decisions(at, omega, nsym)?;
        // where each octet on air lands in the blocks (the same walk as deinterleave_into)
        let place = |len: usize, rows: usize, fill: usize, offset: usize| -> Vec<(usize, usize)> {
            let mut last = len % fill;
            if last == 0 {
                last = fill;
            }
            last += offset;
            let (mut row, mut col) = (0usize, offset);
            let mut out = Vec::with_capacity(len);
            for _ in 0..len {
                if row == rows - 1 && col >= last {
                    row = 0;
                    col += 1;
                }
                out.push((row, col));
                row += 1;
                if row == rows {
                    row = 0;
                    col += 1;
                }
            }
            out
        };
        let pos_data = place(octets, blocks, RS_K, 0);
        let pos_fec = if fec_rows > 0 && fec > 0 { place(fec, fec_rows, RS_N - RS_K, RS_K) } else { Vec::new() };
        // the block position an air bit falls in
        let air_pos = |bit: usize| -> Option<(usize, usize)> {
            if bit < HEADER_LEN {
                return None;
            }
            let o = (bit - HEADER_LEN) / 8;
            if o < octets { pos_data.get(o).copied() } else { pos_fec.get(o - octets).copied() }
        };
        let attempt = |m: &[i32], extra: &[(usize, usize)]| -> Option<(Vec<Frame>, u32, u32)> {
            let bits = Self::bits_of(m);
            let octet = |o: usize| (0..8).fold(0u8, |a, k| a | (bits[HEADER_LEN + 8 * o + k] << k));
            let mut table = vec![[0u8; RS_N]; blocks];
            for (o, &(r, c)) in pos_data.iter().enumerate() {
                table[r][c] = octet(o);
            }
            for (o, &(r, c)) in pos_fec.iter().enumerate() {
                table[r][c] = octet(octets + o);
            }
            let (mut checked, mut ok) = (0u32, 0u32);
            let mut payload = Vec::with_capacity(len);
            for (r, row) in table.iter_mut().enumerate() {
                let n = if r + 1 == blocks { last_len } else { RS_K };
                let sent = if r + 1 == blocks { fec_octets(last_len) } else { 6 };
                if sent > 0 {
                    checked += 1;
                    // punctured parity, plus the octets the caller doubts
                    let mut erased: Vec<usize> = (RS_K + sent..RS_N).collect();
                    erased.extend(extra.iter().filter(|p| p.0 == r).map(|p| p.1));
                    erased.sort_unstable();
                    erased.dedup();
                    let mut fixed = *row;
                    if erased.len() <= 6 && self.gf.correct(&mut fixed, &erased).is_some() {
                        *row = fixed;
                        ok += 1;
                    }
                }
                for &b in &row[..n] {
                    payload.extend((0..8).map(|k| (b >> k) & 1));
                }
            }
            payload.truncate(len);
            let frames: Vec<Frame> = hdlc_frames(&payload).iter().filter_map(|f| avlc(f)).collect();
            (!frames.is_empty()).then_some((frames, checked, ok))
        };
        // the least sure data symbols first
        let mut doubtful: Vec<usize> = (9..nsym).collect();
        doubtful.sort_by(|&a, &b| err[b].total_cmp(&err[a]));
        doubtful.truncate(8);
        let octets_of = |k: usize| -> Vec<(usize, usize)> {
            // a symbol's three bits, and the next symbol's (a wrong decision spoils both changes)
            let mut v: Vec<(usize, usize)> = (3 * k..3 * k + 6).filter_map(air_pos).collect();
            v.dedup();
            v
        };
        let mut result = attempt(&m, &[]);
        // 1) doubtful octets as erasures, the most doubtful first
        for n in 1..=4 {
            if result.is_some() {
                break;
            }
            let extra: Vec<(usize, usize)> = doubtful.iter().take(n).flat_map(|&k| octets_of(k)).collect();
            result = attempt(&m, &extra);
        }
        // 2) the runner-up decision for one or two doubtful symbols
        if result.is_none() {
            'outer: for (a, &ka) in doubtful.iter().enumerate() {
                let mut m1 = m.clone();
                m1[ka] = alt[ka];
                if let Some(r) = attempt(&m1, &[]) {
                    result = Some(r);
                    break;
                }
                for &kb in doubtful.iter().skip(a + 1).take(4) {
                    let mut m2 = m1.clone();
                    m2[kb] = alt[kb];
                    if let Some(r) = attempt(&m2, &[]) {
                        result = Some(r);
                        break 'outer;
                    }
                }
            }
        }
        let (frames, rs_checked, rs_ok) = result?;
        Some(Burst { t: (self.base + at as u64) as f64 / FS_V, channel_hz: self.offset_hz, bits: len as u32, rs_checked, rs_ok, frames, points })
    }

    pub fn seconds(&self) -> f64 {
        (self.base + self.x.len() as u64) as f64 / FS_V
    }

    pub fn fs(&self) -> f64 {
        self.fs
    }
}

fn descramble(bits: &mut [u8], lfsr: &mut u16) {
    for b in bits.iter_mut() {
        let x = ((*lfsr) ^ (*lfsr >> 14)) as u8 & 1;
        *lfsr = (*lfsr >> 1) | ((x as u16) << 14);
        *b ^= x;
    }
}

/// An aircraft or ground station heard.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Station {
    pub addr: u32,
    /// "aircraft" or "ground".
    pub kind: &'static str,
    pub reg: Option<String>,
    pub flight: Option<String>,
    pub frames: u32,
    pub first_s: f64,
    pub last_s: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Message {
    pub t: f64,
    pub channel_hz: f64,
    pub from: u32,
    pub to: u32,
    pub acars: Acars,
}

#[derive(Default, Serialize)]
pub struct Summary {
    pub bursts: u32,
    pub frames: u32,
    pub stations: Vec<Station>,
    pub messages: Vec<Message>,
    /// Symbols of the bursts whose Reed–Solomon blocks held.
    #[serde(skip)]
    points: Vec<Complex32>,
}

impl Summary {
    /// Where the symbols of the bursts that decoded lay.
    pub fn constellation(&self) -> Option<Constellation> {
        constellation::measure("d8psk", 2, &self.points, &constellation::phases(8, 0.0))
    }

    pub fn add(&mut self, b: &Burst) {
        self.bursts += 1;
        if b.rs_ok > 0 {
            constellation::keep_burst(&mut self.points, &b.points, 20_000);
        }
        for f in &b.frames {
            self.frames += 1;
            for (a, is_src) in [(f.src, true), (f.dst, false)] {
                let kind = match a.kind {
                    1 => "aircraft",
                    4 | 5 => "ground",
                    _ => continue,
                };
                let s = match self.stations.iter_mut().find(|s| s.addr == a.addr && s.kind == kind) {
                    Some(s) => s,
                    None => {
                        self.stations.push(Station { addr: a.addr, kind, first_s: b.t, ..Default::default() });
                        self.stations.last_mut().unwrap()
                    }
                };
                if is_src {
                    s.frames += 1;
                }
                s.last_s = b.t;
                if let Some(ac) = &f.acars {
                    if kind == "aircraft" {
                        let reg = ac.reg.trim_start_matches('.').trim().to_string();
                        if !reg.is_empty() {
                            s.reg = Some(reg);
                        }
                        if let Some(fl) = ac.flight.as_ref().filter(|x| !x.is_empty()) {
                            s.flight = Some(fl.clone());
                        }
                    }
                }
            }
            if let Some(ac) = &f.acars {
                self.messages.push(Message { t: b.t, channel_hz: b.channel_hz, from: f.src.addr, to: f.dst.addr, acars: ac.clone() });
                if self.messages.len() > 100 {
                    self.messages.remove(0);
                }
            }
        }
    }
}

/// Several VDL2 channels from one stream (Europe's four sit within 250 kHz).
pub struct Listener {
    pub channels: Vec<Channel>,
    pub summary: Summary,
    samples: u64,
    fs: f64,
}

impl Listener {
    pub fn new(fs: f64, offsets: &[f64]) -> Self {
        Self { channels: offsets.iter().map(|&o| Channel::new(fs, o)).collect(), summary: Summary::default(), samples: 0, fs }
    }

    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let mut n = 0;
        for c in self.channels.iter_mut() {
            for b in c.push(iq) {
                n += 1;
                self.summary.add(&b);
            }
        }
        n
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }
}

/// For development: every place the preamble fits at least `min_score` on one channel, with its score, the power
/// over the floor, the header's length (if it decodes) and the frames whose CRC held.
pub fn diagnose(iq: &[Complex32], fs: f64, offset_hz: f64, min_score: f32) -> Vec<(f64, f32, f32, Option<u32>, usize)> {
    let mut c = Channel::new(fs, offset_hz);
    for ch in iq.chunks(1 << 18) {
        // run the front end only
        c.tmp.clear();
        c.tmp.extend_from_slice(ch);
        c.mixer.process(&mut c.tmp);
        for st in c.stages.iter_mut() {
            c.tmp2.clear();
            st.process(&c.tmp, &mut c.tmp2);
            std::mem::swap(&mut c.tmp, &mut c.tmp2);
        }
        c.tmp2.clear();
        c.chan.process(&c.tmp, &mut c.tmp2);
        let step = c.rate_in / FS_V;
        for k in 0..c.tmp2.len() {
            let v = c.tmp2[k];
            while c.pos < 1.0 {
                let f = c.pos as f32;
                c.x.push(c.prev_in * (1.0 - f) + v * f);
                c.pos += step;
            }
            c.pos -= 1.0;
            c.prev_in = v;
        }
    }
    let mut p: Vec<f32> = c.x.iter().map(|v| v.norm_sqr()).collect();
    p.sort_by(f32::total_cmp);
    let floor = p[p.len() / 2].max(1e-12);
    let mut out = Vec::new();
    let mut i = 0;
    while i + 16 * SPS + 400 < c.x.len() {
        let Some((sc, w)) = c.preamble_at(i) else { i += 1; continue };
        if sc < min_score {
            i += 1;
            continue;
        }
        let (mut at, mut best, mut om) = (i, sc, w);
        for j in i + 1..i + SPS {
            if let Some((s2, w2)) = c.preamble_at(j) {
                if s2 > best {
                    (at, best, om) = (j, s2, w2);
                }
            }
        }
        let pw = (0..16).map(|k| c.x[at + k * SPS].norm_sqr()).sum::<f32>() / 16.0 / floor;
        let len = c.header_needs(at, om).flatten().map(|_| {
            let mut bits = c.symbols(at, om, 16, 9).unwrap();
            let mut lfsr = LFSR_IV;
            descramble(&mut bits, &mut lfsr);
            decode_header(bits[..HEADER_LEN].iter().fold(0u32, |a, &b| (a << 1) | b as u32)).unwrap_or(0)
        });
        let frames = c.decode(at, om).map_or(0, |b| b.frames.len());
        out.push((at as f64 / FS_V, best, 10.0 * pw.log10(), len, frames));
        i = at + SPS;
    }
    out
}

/// One capture: a VDL2 channel `offset_hz` from the centre.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Summary> {
    let mut l = Listener::new(fs, &[offset_hz]);
    for c in iq.chunks(1 << 18) {
        l.push(c);
    }
    // a long capture's tail: flush with silence so a burst at the end gets decoded
    l.push(&vec![Complex32::default(); (fs * 0.6) as usize]);
    (l.summary.bursts > 0).then_some(l.summary)
}

// ---------- synthesis (tests and the demo) ----------

fn hdlc_bits(frames: &[Vec<u8>]) -> Vec<u8> {
    let flag = |v: &mut Vec<u8>| (0..8).for_each(|k| v.push((0x7E >> k) & 1));
    let mut bits = Vec::new();
    for f in frames {
        let mut ones = 0;
        for &b in f {
            for k in 0..8 {
                let bit = (b >> k) & 1;
                bits.push(bit);
                ones = if bit == 1 { ones + 1 } else { 0 };
                if ones == 5 {
                    bits.push(0);
                    ones = 0;
                }
            }
        }
        flag(&mut bits);
    }
    bits
}

/// An AVLC I-frame carrying an ACARS downlink from `icao` to ground station `gs`.
pub fn acars_frame(icao: u32, gs: u32, reg: &str, label: &str, flight: &str, text: &str) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend(address_bytes(Address { addr: gs, kind: 4 }, false));
    f.extend(address_bytes(Address { addr: icao, kind: 1 }, true));
    f.push(0x00); // I-frame
    f.extend([0xFF, 0xFF, 0x01]);
    f.extend(acars::downlink(reg, label, flight, text));
    let fcs = !crc_x25(&f, 0xFFFF);
    f.extend(fcs.to_le_bytes());
    f
}

/// A whole burst's symbols (phase changes in π/4, after the preamble) for these AVLC frames.
fn burst_steps(frames: &[Vec<u8>], gf: &Gf) -> Vec<u8> {
    let payload = hdlc_bits(frames);
    let len = payload.len();
    let octets = len.div_ceil(8);
    let mut data = vec![0u8; octets];
    for (i, &b) in payload.iter().enumerate() {
        data[i / 8] |= b << (i % 8);
    }
    let full = octets / RS_K;
    let last = octets % RS_K;
    let blocks = full + (last > 0) as usize;
    // the frames go into the blocks row by row; on air they go column by column (the receiver undoes that)
    let mut table = vec![[0u8; RS_N]; blocks];
    for (i, &b) in data.iter().enumerate() {
        table[i / RS_K][i % RS_K] = b;
    }
    let air_data = interleave_from(blocks, octets, RS_K, 0, &table);
    let last_len = if last == 0 { RS_K } else { last };
    for (r, row) in table.iter_mut().enumerate() {
        let p = gf.parity(&row[..RS_K]);
        let n = if r + 1 == blocks { fec_octets(last_len) } else { 6 };
        row[RS_K..RS_K + n].copy_from_slice(&p[..n]);
    }
    let fec_rows = if fec_octets(last_len) == 0 { blocks - 1 } else { blocks };
    let fec_len = full * 6 + fec_octets(last);
    let parity = if fec_rows > 0 { interleave_from(fec_rows, fec_len, RS_N - RS_K, RS_K, &table) } else { Vec::new() };
    let mut bits: Vec<u8> = (0..25).rev().map(|k| ((header_for(len as u32) >> k) & 1) as u8).collect();
    for &b in air_data.iter().chain(&parity) {
        bits.extend((0..8).map(|k| (b >> k) & 1));
    }
    while bits.len() % 3 != 0 {
        bits.push(0);
    }
    let mut lfsr = LFSR_IV;
    descramble(&mut bits, &mut lfsr);
    bits.chunks(3).map(|c| GRAY.iter().position(|&g| g == (c[0] << 2 | c[1] << 1 | c[2])).unwrap() as u8).collect()
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }
}

/// Bursts at the given times (s) on a channel `offset_hz` from the centre, complex baseband at `fs`, in noise.
pub fn synth_capture(bursts: &[(f64, Vec<Vec<u8>>)], seconds: f64, fs: f64, offset_hz: f64, freq_err_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let gf = Gf::new();
    let mut g = Lcg(seed);
    let n = (seconds * fs) as usize;
    let mut out: Vec<Complex32> = (0..n).map(|_| Complex32::new(noise * g.next(), noise * g.next())).collect();
    let spsf = fs / SYMBOL_RATE;
    for (t0, frames) in bursts {
        let steps = burst_steps(frames, &gf);
        // absolute phases: the preamble, then each step on top of the last
        let mut ph: Vec<f64> = PREAMBLE.iter().map(|&p| p as f64 * std::f64::consts::FRAC_PI_4).collect();
        let mut cur = *ph.last().unwrap();
        for &s in &steps {
            cur += s as f64 * std::f64::consts::FRAC_PI_4;
            ph.push(cur);
        }
        // raised cosine (α 0.6) between symbol points, ±3 symbols
        let rc = |t: f64| {
            let a = 0.6;
            let x = std::f64::consts::PI * t;
            let s = if t.abs() < 1e-9 { 1.0 } else { x.sin() / x };
            let d = 1.0 - (2.0 * a * t).powi(2);
            s * if d.abs() < 1e-6 { std::f64::consts::FRAC_PI_4 } else { (a * x).cos() / d }
        };
        let start = (t0 * fs) as i64;
        let len = ((ph.len() + 6) as f64 * spsf) as i64;
        for i in 0..len {
            let idx = start + i;
            if idx < 0 || idx >= n as i64 {
                continue;
            }
            let ts = i as f64 / spsf - 3.0; // in symbols, the first symbol at 3
            let k0 = ts.floor() as i64;
            let mut v = Complex32::default();
            for k in k0 - 3..=k0 + 3 {
                if k < 0 || k as usize >= ph.len() {
                    continue;
                }
                v += Complex32::from_polar(rc(ts - k as f64) as f32, ph[k as usize] as f32);
            }
            let rot = 2.0 * std::f64::consts::PI * (offset_hz + freq_err_hz) * idx as f64 / fs;
            out[idx as usize] += v * Complex32::from_polar(0.3, rot as f32);
        }
    }
    out
}

/// The demo's traffic: a few aircraft talking to a ground station, a burst every ~0.7 s, `seconds` from `t0`.
pub fn demo_bursts(t0: f64, seconds: f64) -> Vec<(f64, Vec<Vec<u8>>)> {
    let planes = [(0x48_AE12, "SP-LWA", "LO3916", "H1", "#DFB/PER/FUEL 12.4 ETA 1932"), (0x3C_6589, "D-AIZQ", "LH1622", "Q0", "LDR 3C6589"), (0x49_D2A1, "OK-TVR", "QS1153", "5Z", "/WX EPWA")];
    let mut out = Vec::new();
    // every burst that starts in the window and has 50 ms to finish inside it
    let mut k = (t0 / 0.7).ceil() as i64;
    while (k as f64) * 0.7 < t0 + seconds - 0.05 {
        let (icao, reg, fl, label, text) = planes[k as usize % planes.len()];
        out.push((k as f64 * 0.7 - t0, vec![acars_frame(icao, 0x29_0A3C, reg, label, fl, text)]));
        k += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_and_addresses_round_trip() {
        for len in [11u32, 200, 1993, 8191] {
            let h = header_for(len);
            assert_eq!(decode_header(h), Some(len));
            // one flipped bit is corrected
            for bit in 0..22 {
                assert_eq!(decode_header(h ^ (1 << bit)), Some(len), "len {len} bit {bit}");
            }
        }
        let a = Address { addr: 0x48AE12, kind: 1 };
        assert_eq!(address(&address_bytes(a, true)), a);
        let gs = Address { addr: 0x290A3C, kind: 4 };
        assert_eq!(address(&address_bytes(gs, false)), gs);
    }

    #[test]
    fn coding_round_trips() {
        let gf = Gf::new();
        let mut block = [0u8; RS_N];
        for (i, v) in block.iter_mut().take(RS_K).enumerate() {
            *v = (i * 7 + 1) as u8;
        }
        let p = gf.parity(&block[..RS_K]);
        block[RS_K..].copy_from_slice(&p);
        assert!(gf.syndromes_zero(&block));
        block[10] ^= 4;
        assert!(!gf.syndromes_zero(&block));
        // up to three errors are repaired; with two parity octets missing, two more
        let good = { let mut b = block; b[10] ^= 4; b };
        let mut bad = good;
        for (j, v) in [(3, 0x55), (100, 1), (250, 0xFF)] {
            bad[j] ^= v;
        }
        assert_eq!(gf.correct(&mut bad, &[]), Some(3));
        assert_eq!(bad, good);
        let mut bad = good;
        bad[253] = 0;
        bad[254] = 0;
        bad[7] ^= 9;
        bad[200] ^= 0x80;
        assert!(gf.correct(&mut bad, &[253, 254]).is_some());
        assert_eq!(bad, good);
        // interleaving over three blocks, the last short
        let data: Vec<u8> = (0..600).map(|i| (i % 251) as u8).collect();
        let mut t = vec![[0u8; RS_N]; 3];
        deinterleave_into(&data, 3, RS_K, 0, &mut t);
        assert_eq!(interleave_from(3, 600, RS_K, 0, &t), data);
        let f = acars_frame(0x48AE12, 0x290A3C, "SP-LWA", "H1", "LO3916", "HELLO");
        let fr = avlc(&f).unwrap();
        let ac = fr.acars.unwrap();
        assert!(ac.crc_ok);
        assert_eq!((ac.reg.as_str(), ac.label.as_str(), ac.flight.as_deref(), ac.text.as_str()), (".SP-LWA", "H1", Some("LO3916"), "HELLO"));
    }

    #[test]
    fn weak_bursts() {
        // 80 short messages ~14 dB over the noise in the channel. The decoder reads 67 of them; without the
        // soft-decision retries 52 come through, with differential instead of coherent detection only 5
        let fs = 250e3;
        let text = "/ZZZZ.TI2/024ZZZZ1A2B";
        let bursts: Vec<_> = (0..20).map(|k| (0.02 + 0.06 * k as f64, vec![acars_frame(0x48AE12, 0x290A3C, "SP-LWA", "B9", "LO3916", text)])).collect();
        let mut read = 0;
        for seed in 1..=4 {
            let x = synth_capture(&bursts, 1.3, fs, 0.0, 300.0, 0.45, seed);
            let Some(s) = report(&x, fs, 0.0) else { continue };
            for m in s.messages.iter().filter(|m| m.acars.crc_ok) {
                assert_eq!((m.from, m.to), (0x48AE12, 0x290A3C));
                assert_eq!((m.acars.reg.as_str(), m.acars.flight.as_deref(), m.acars.text.as_str()), (".SP-LWA", Some("LO3916"), text));
                read += 1;
            }
        }
        assert!(read >= 60, "{read} of 80");
    }

    #[test]
    fn bursts_through_the_radio() {
        let fs = 2_000_000.0;
        let long_text: String = (0..60).map(|i| format!("ROUTE{i:02} ")).collect();
        let bursts = vec![
            (0.05, vec![acars_frame(0x48AE12, 0x290A3C, "SP-LWA", "H1", "LO3916", "FUEL 12.4")]),
            // a long one: three RS blocks, the parity interleaved
            (0.25, vec![acars_frame(0x3C6589, 0x290A3C, "D-AIZQ", "H1", "LH1622", &long_text)]),
        ];
        for (err, noise) in [(0.0, 0.02), (700.0, 0.1)] {
            let x = synth_capture(&bursts, 0.6, fs, 300e3, err, noise, 4);
            let s = report(&x, fs, 300e3).expect("bursts");
            assert_eq!(s.bursts, 2, "err {err}");
            assert_eq!(s.messages.len(), 2, "err {err}");
            let m = &s.messages[1].acars;
            assert!(m.crc_ok && m.text.starts_with("ROUTE00") && m.text.ends_with("ROUTE59"), "{m:?}");
            let plane = s.stations.iter().find(|st| st.addr == 0x48AE12).unwrap();
            assert_eq!((plane.kind, plane.reg.as_deref(), plane.flight.as_deref()), ("aircraft", Some("SP-LWA"), Some("LO3916")));
            assert!(s.stations.iter().any(|st| st.kind == "ground" && st.addr == 0x290A3C));
        }
    }

    #[test]
    fn the_bursts_constellation() {
        // as in weak_bursts: 0.45 is about 14 dB over the noise in the channel
        let fs = 250e3;
        let bursts: Vec<_> = (0..6).map(|k| (0.02 + 0.08 * k as f64, vec![acars_frame(0x48AE12, 0x290A3C, "SP-LWA", "H1", "LO3916", "FUEL 12.4")])).collect();
        // `fall`: the level drops 10 dB from the first burst to the last, the noise with it, as from aircraft further
        // and further away
        let mer = |noise: f32, fall: bool| {
            let mut iq = synth_capture(&bursts, 0.6, fs, 0.0, 300.0, noise, 4);
            let n = iq.len() as f32;
            if fall {
                iq.iter_mut().enumerate().for_each(|(i, v)| *v *= 1.0 - 0.684 * i as f32 / n);
            }
            let s = report(&iq, fs, 0.0).expect("bursts");
            let c = s.constellation().expect("constellation");
            assert_eq!((c.modulation, c.ideal.len()), ("d8psk", 16));
            c.mer_db
        };
        let (clean, noisy, falling) = (mer(0.05, false), mer(0.45, false), mer(0.05, true));
        assert!(clean > 25.0 && (11.0..18.0).contains(&noisy), "{clean} {noisy}");
        // each burst on its own level
        assert!((falling - clean).abs() < 1.5, "{clean} {falling}");
    }
}



