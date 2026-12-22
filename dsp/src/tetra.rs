//! TETRA base station identity from its synchronisation bursts. Only the open
//! broadcast a cell uses to introduce itself to radios (BSCH: MCC, MNC, colour code, slot and frame numbers; and
//! the SYSINFO that follows it: carrier, location area, services). Calls are not touched.
//!
//! Chain per ETSI EN 300 392-2: π/4-DQPSK 18 kBd, RRC 0.35, Oerder–Meyr symbol timing, the 38-bit synchronisation
//! training sequence y, descrambling (CRC-32 polynomial, colour code 0 for the BSCH), deinterleaving (120, 11),
//! 2/3 depuncturing, Viterbi of the 1/4 mother code (K = 5), CRC-16. Layout and constants after osmo-tetra.

use std::collections::HashMap;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::filter::{ComplexDecimator, lowpass, resample_poly};
use crate::fm::Mixer;

pub const RS: f64 = 18000.0;
const SPS: usize = 8;
pub const FS: f64 = RS * SPS as f64;
const Y: [u8; 38] = [1, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 0, 1, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1];
const TAPS: [usize; 14] = [1, 2, 4, 5, 7, 8, 10, 11, 12, 16, 22, 23, 26, 32];
const PUNCTURE: [usize; 3] = [1, 2, 5];
const BLOCK: usize = 1800;

/// Root raised cosine, unit energy.
pub fn rrc(alpha: f64, sps: usize, span: usize) -> Vec<f32> {
    let n = (2 * span * sps + 1) as i64;
    let h: Vec<f64> = (0..n)
        .map(|i| {
            let t = (i - (span * sps) as i64) as f64 / sps as f64;
            if t == 0.0 {
                1.0 - alpha + 4.0 * alpha / std::f64::consts::PI
            } else if ((t.abs() - 1.0 / (4.0 * alpha)).abs()) < 1e-9 {
                let pi = std::f64::consts::PI;
                alpha / 2f64.sqrt() * ((1.0 + 2.0 / pi) * (pi / (4.0 * alpha)).sin() + (1.0 - 2.0 / pi) * (pi / (4.0 * alpha)).cos())
            } else {
                let pi = std::f64::consts::PI;
                ((pi * t * (1.0 - alpha)).sin() + 4.0 * alpha * t * (pi * t * (1.0 + alpha)).cos())
                    / (pi * t * (1.0 - (4.0 * alpha * t).powi(2)))
            }
        })
        .collect();
    let e = h.iter().map(|v| v * v).sum::<f64>().sqrt();
    h.iter().map(|v| (v / e) as f32).collect()
}

fn convolve_same(x: &[Complex32], h: &[f32]) -> Vec<Complex32> {
    let half = h.len() / 2;
    (0..x.len())
        .map(|n| {
            let mut acc = Complex32::default();
            for (k, &c) in h.iter().enumerate() {
                let i = n as i64 + half as i64 - k as i64;
                if i >= 0 && (i as usize) < x.len() {
                    acc += x[i as usize] * c;
                }
            }
            acc
        })
        .collect()
}

/// Samples at the optimal instants: the clock phase from Oerder–Meyr every BLOCK symbols, unwrapped and
/// interpolated linearly between block centres.
fn symbols(y: &[Complex32]) -> Vec<Complex32> {
    let nb = y.len() / (BLOCK * SPS);
    if nb == 0 {
        return Vec::new();
    }
    let mut angles = Vec::with_capacity(nb);
    for b in 0..nb {
        let mut e = Complex32::default();
        for n in b * BLOCK * SPS..(b + 1) * BLOCK * SPS {
            let ph = -2.0 * std::f64::consts::PI * n as f64 / SPS as f64;
            e += Complex32::from_polar(y[n].norm_sqr(), ph as f32);
        }
        angles.push(e.arg() as f64);
    }
    // unwrap
    for i in 1..angles.len() {
        let mut d = angles[i] - angles[i - 1];
        while d > std::f64::consts::PI {
            d -= 2.0 * std::f64::consts::PI;
        }
        while d < -std::f64::consts::PI {
            d += 2.0 * std::f64::consts::PI;
        }
        angles[i] = angles[i - 1] + d;
    }
    let tau: Vec<f64> = angles.iter().map(|a| -a * SPS as f64 / (2.0 * std::f64::consts::PI)).collect();
    let centres: Vec<f64> = (0..nb).map(|i| (i as f64 + 0.5) * BLOCK as f64).collect();
    let interp = |k: f64| {
        if k <= centres[0] {
            return tau[0];
        }
        if k >= centres[nb - 1] {
            return tau[nb - 1];
        }
        let i = ((k - centres[0]) / BLOCK as f64).floor() as usize;
        let f = (k - centres[i]) / BLOCK as f64;
        tau[i] * (1.0 - f) + tau[i + 1] * f
    };
    let count = (y.len() - 2 * SPS) / SPS;
    let mut out = Vec::with_capacity(count);
    for k in 0..count {
        let t = (k * SPS) as f64 + interp(k as f64);
        if t < 0.0 || t >= (y.len() - 1) as f64 {
            continue;
        }
        let i0 = t.floor() as usize;
        let fr = (t - i0 as f64) as f32;
        out.push(y[i0] * (1.0 - fr) + y[i0 + 1] * fr);
    }
    out
}

/// Dibits from the phase changes; a residual rotation is removed per block (for π/4-DQPSK d⁴ ≈ −|d|⁴).
fn dibits(s: &[Complex32]) -> (Vec<u8>, Vec<Complex32>) {
    let mut d: Vec<Complex32> = s.windows(2).map(|w| w[1] * w[0].conj()).collect();
    for c in d.chunks_mut(BLOCK) {
        let sum: Complex32 = c.iter().map(|v| v.powi(4)).sum();
        let rot = Complex32::from_polar(1.0, -(-sum).arg() / 4.0);
        c.iter_mut().for_each(|v| *v *= rot);
    }
    let mut b = Vec::with_capacity(2 * d.len());
    for v in &d {
        let a = v.arg();
        b.push((a < 0.0) as u8); // +π/4 → 00, +3π/4 → 01, −3π/4 → 11, −π/4 → 10
        b.push((a.abs() > std::f32::consts::FRAC_PI_2) as u8);
    }
    (b, d)
}

fn scrambler(e30: &[u8; 30], n: usize) -> Vec<u8> {
    let mut p: Vec<u8> = vec![1, 1];
    p.extend(e30.iter().rev());
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let v = TAPS.iter().fold(0u8, |acc, &i| acc ^ p[p.len() - i]);
        p.push(v);
        out.push(v);
    }
    out
}

fn deinterleave(b: &[u8], k: usize, a: usize) -> Vec<u8> {
    (1..=k).map(|i| b[(a * i) % k]).collect()
}

fn interleave(c: &[u8], k: usize, a: usize) -> Vec<u8> {
    let mut t = vec![0u8; k];
    for i in 1..=k {
        t[(a * i) % k] = c[i - 1];
    }
    t
}

/// Mother code outputs for state (u1…u4 = the last four inputs) and input u.
fn outputs(s: usize, u: u8) -> [u8; 4] {
    let (u1, u2, u3, u4) = ((s & 1) as u8, (s >> 1 & 1) as u8, (s >> 2 & 1) as u8, (s >> 3 & 1) as u8);
    [u ^ u1 ^ u4, u ^ u2 ^ u3 ^ u4, u ^ u1 ^ u2 ^ u4, u ^ u1 ^ u3 ^ u4]
}

/// 2/3 depuncturing (positions 1, 2, 5 of every 8) and Viterbi of the 1/4, K = 5 code, ended with zeros.
fn viterbi_23(b: &[u8], n: usize) -> Vec<u8> {
    let mut soft = vec![0f32; 4 * n];
    for j in 1..=b.len() {
        let k = 8 * ((j - 1) / 3) + PUNCTURE[(j - 1) % 3];
        if k - 1 < soft.len() {
            soft[k - 1] = 1.0 - 2.0 * b[j - 1] as f32;
        }
    }
    let mut metric = [-1e9f32; 16];
    metric[0] = 0.0;
    let mut from = vec![[0u8; 16]; n];
    for k in 0..n {
        let sk = &soft[4 * k..4 * k + 4];
        let mut next = [-1e9f32; 16];
        for s in 0..16 {
            for u in 0..2u8 {
                let ns = ((s << 1) | u as usize) & 0xF;
                let o = outputs(s, u);
                let m = metric[s] + (0..4).map(|i| (1.0 - 2.0 * o[i] as f32) * sk[i]).sum::<f32>();
                if m > next[ns] {
                    next[ns] = m;
                    from[k][ns] = s as u8;
                }
            }
        }
        metric = next;
    }
    let mut s = 0usize;
    let mut out = vec![0u8; n];
    for k in (0..n).rev() {
        out[k] = (s & 1) as u8;
        s = from[k][s] as usize;
    }
    out
}

fn crc16(bits: &[u8]) -> u16 {
    let mut reg: u16 = 0xFFFF;
    for &b in bits {
        let fb = (reg >> 15) as u8 & 1 ^ b;
        reg <<= 1;
        if fb == 1 {
            reg ^= 0x1021;
        }
    }
    reg ^ 0xFFFF
}

fn crc16_ok(bits: &[u8], n_info: usize) -> bool {
    let par = crc16(&bits[..n_info]);
    (0..16).all(|i| bits[n_info + i] == (par >> (15 - i) & 1) as u8)
}

fn field(bits: &[u8], at: usize, len: usize) -> u32 {
    bits[at..at + len].iter().fold(0u32, |v, &b| v << 1 | b as u32)
}

/// The synchronisation block (BSCH).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Bsch {
    pub system_code: u8,
    pub colour: u8,
    pub timeslot: u8,
    pub frame: u8,
    pub multiframe: u8,
    pub sharing: u8,
    pub mcc: u16,
    pub mnc: u16,
    pub neighbour_info: u8,
    pub service_level: u8,
    pub late_entry: bool,
}

fn bsch(sb: &[u8]) -> Option<Bsch> {
    let s = scrambler(&[0; 30], 120);
    let b: Vec<u8> = sb.iter().zip(&s).map(|(a, b)| a ^ b).collect();
    let d = viterbi_23(&deinterleave(&b, 120, 11), 80);
    if !crc16_ok(&d, 60) {
        return None;
    }
    Some(Bsch {
        system_code: field(&d, 0, 4) as u8,
        colour: field(&d, 4, 6) as u8,
        timeslot: field(&d, 10, 2) as u8 + 1,
        frame: field(&d, 12, 5) as u8,
        multiframe: field(&d, 17, 6) as u8,
        sharing: field(&d, 23, 2) as u8,
        mcc: field(&d, 31, 10) as u16,
        mnc: field(&d, 41, 14) as u16,
        neighbour_info: field(&d, 55, 2) as u8,
        service_level: field(&d, 57, 2) as u8,
        late_entry: field(&d, 59, 1) == 1,
    })
}

/// Extended colour code seeding the scrambler: MCC (10) | MNC (14) | colour (6), most significant first.
fn e30(mcc: u16, mnc: u16, colour: u8) -> [u8; 30] {
    let v = (mcc as u32) << 20 | (mnc as u32) << 6 | colour as u32;
    std::array::from_fn(|i| (v >> (29 - i) & 1) as u8)
}

/// Block 2 of a synchronisation burst (BNCH or SCH/HD): 124 bits when the CRC holds.
fn block2(b216: &[u8], e: &[u8; 30]) -> Option<Vec<u8>> {
    let s = scrambler(e, 216);
    let b: Vec<u8> = b216.iter().zip(&s).map(|(a, b)| a ^ b).collect();
    let d = viterbi_23(&deinterleave(&b, 216, 101), 144);
    crc16_ok(&d, 124).then(|| d[..124].to_vec())
}

/// BS service details, bit by bit from the most significant (EN 300 392-2 §18.5.2).
pub const SERVICES: [&str; 12] = [
    "registration_required",
    "deregistration_required",
    "priority_cell",
    "never_minimum_mode",
    "migration",
    "system_wide_services",
    "voice",
    "circuit_data",
    "reserved",
    "packet_data",
    "air_encryption",
    "advanced_link",
];

/// What SYSINFO tells about the cell.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct SysInfo {
    pub main_carrier: u16,
    pub band: u8,
    pub downlink_mhz: f64,
    /// Where the radios transmit (band 4 only, from the duplex spacing table).
    pub uplink_mhz: Option<f64>,
    pub max_power_dbm: i32,
    pub rxlev_min_dbm: i32,
    pub location_area: u16,
    pub subscriber_classes: u16,
    pub services: Vec<&'static str>,
}

fn sysinfo(d: &[u8]) -> SysInfo {
    let band = field(d, 16, 4) as u8;
    let carrier = field(d, 4, 12) as u16;
    let off = [0.0, 0.00625, -0.00625, 0.0125][field(d, 20, 2) as usize];
    let downlink = band as f64 * 100.0 + carrier as f64 * 0.025 + off;
    let duplex = [10.0, 7.0, 0.0, 8.0, 5.0, 9.5].get(field(d, 22, 3) as usize).copied();
    let reverse = field(d, 25, 1) == 1;
    let svc = field(d, 112, 12);
    SysInfo {
        main_carrier: carrier,
        band,
        downlink_mhz: (downlink * 1e5).round() / 1e5,
        uplink_mhz: if band == 4 { duplex.map(|dx| ((downlink - dx * if reverse { -1.0 } else { 1.0 }) * 1e5).round() / 1e5) } else { None },
        max_power_dbm: 10 + 5 * field(d, 28, 3) as i32,
        rxlev_min_dbm: -125 + 5 * field(d, 31, 4) as i32,
        location_area: field(d, 82, 14) as u16,
        subscriber_classes: field(d, 96, 16) as u16,
        services: (0..12).filter(|i| svc >> (11 - i) & 1 == 1).map(|i| SERVICES[i]).collect(),
    }
}

/// A synchronisation burst found in the stream.
#[derive(Clone, Debug)]
pub struct Burst {
    pub at_s: f64,
    pub y_errors: u32,
    pub bsch: Option<Bsch>,
    pub sysinfo: Option<SysInfo>,
    /// Block 2 decoded (any MAC PDU), whether or not it was SYSINFO.
    pub block2_ok: bool,
}

/// Brings the carrier at `offset_hz` to 144 kS/s (8 samples per symbol).
pub fn to_tetra_rate(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Complex32> {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    // integer decimation to a few hundred kHz, then a rational step with small factors: a decimation that leaves
    // a fractional rate (4.56 MS/s / 11) makes the ratio huge (28800/82909)
    let fsi = fs.round() as u64;
    let d = (1..=(fs / 300e3).floor().max(1.0) as u64)
        .rev()
        .filter(|d| fsi % d == 0)
        .min_by_key(|&d| {
            let f1 = fsi / d;
            let g = gcd(FS as u64, f1);
            ((FS as u64 / g) * (f1 / g), u64::MAX - d)
        })
        .unwrap_or(1) as usize;
    let (x, fs1) = if d >= 2 {
        let mut y = Vec::with_capacity(x.len() / d + 1);
        ComplexDecimator::new(lowpass(8 * d + 1, 30e3, fs), d).process(&x, &mut y);
        (y, fs / d as f64)
    } else {
        (x, fs)
    };
    let g = gcd(FS.round() as u64, fs1.round() as u64);
    resample_poly(&x, (FS.round() as u64 / g) as usize, (fs1.round() as u64 / g) as usize)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Synchronisation bursts in 144 kS/s IQ, and the median phase error of the constellation (degrees).
pub fn analyse(y: &[Complex32]) -> (Vec<Burst>, f32) {
    analyse_symbols(&matched_symbols(y))
}

/// The symbols of 144 kS/s IQ: through the matched filter, at their instants.
fn matched_symbols(y: &[Complex32]) -> Vec<Complex32> {
    symbols(&convolve_same(y, &rrc(0.35, SPS, 8)))
}

/// π/4-DQPSK's symbols lie on eight phases, every other symbol on the four between the others'.
fn constellation(s: &[Complex32]) -> Option<Constellation> {
    let ideal = constellation::phases(8, 0.0);
    constellation::measure("pi4_dqpsk", 2, &constellation::onto_phases(s, 8, 0.0), &ideal)
}

fn analyse_symbols(s: &[Complex32]) -> (Vec<Burst>, f32) {
    let (b, d) = dibits(s);
    let mut out = Vec::new();
    if b.len() > 300 {
        for p in (200..b.len() - 38).step_by(2) {
            let errors = (0..38).filter(|&i| b[p + i] != Y[i]).count() as u32;
            if errors > 4 {
                continue;
            }
            let r = bsch(&b[p - 120..p]);
            let (mut info, mut ok2) = (None, false);
            if let Some(r) = &r {
                if p + 284 <= b.len() {
                    if let Some(d2) = block2(&b[p + 68..p + 284], &e30(r.mcc, r.mnc, r.colour)) {
                        ok2 = true;
                        if field(&d2, 0, 2) == 2 && field(&d2, 2, 2) == 0 {
                            info = Some(sysinfo(&d2));
                        }
                    }
                }
            }
            out.push(Burst { at_s: p as f64 / 2.0 / RS, y_errors: errors, bsch: r, sysinfo: info, block2_ok: ok2 });
        }
    }
    let mut err: Vec<f32> = d.iter().map(|v| (v.arg().to_degrees().rem_euclid(90.0) - 45.0).abs()).collect();
    let mid = err.len() / 2;
    let phase_error = if err.is_empty() { 90.0 } else { *err.select_nth_unstable_by(mid, f32::total_cmp).1 };
    (out, phase_error)
}

/// What one capture tells about a TETRA cell.
#[derive(Clone, Debug, Serialize)]
pub struct Cell {
    /// Where the carrier was found, relative to the capture centre, Hz.
    pub offset_hz: f64,
    pub bursts: u32,
    pub good: u32,
    pub mcc: u16,
    pub mnc: u16,
    pub colour: u8,
    pub system_code: u8,
    pub sysinfo: Option<SysInfo>,
    pub seconds: f32,
    #[serde(skip)]
    pub constellation: Option<Constellation>,
}

/// Where the carrier near `offset_hz` really is: the 25 kHz stretch within ±100 kHz holding the most power, then
/// its centre of mass. The sweep places a narrow signal only to its bin (100 kHz), and the decoder needs the
/// carrier within about 2 kHz.
pub fn carrier_centre(iq: &[Complex32], fs: f64, offset_hz: f64) -> f64 {
    let m = ((fs / 1000.0) as usize).next_power_of_two().max(256);
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(m);
    let win = crate::sweep::hann(m);
    let mut psd = vec![0f32; m];
    for b in iq.chunks_exact(m).take(300) {
        let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * *w).collect();
        fft.process(&mut buf);
        for (k, v) in buf.iter().enumerate() {
            psd[(k + m / 2) % m] += v.norm_sqr();
        }
    }
    let bin = fs / m as f64;
    let freq = |k: usize| (k as f64 - (m / 2) as f64) * bin;
    let half = ((12.5e3 / bin).round() as usize).max(1);
    let mut best = (f32::MIN, offset_hz);
    for c in half..m - half {
        let f = freq(c);
        if (f - offset_hz).abs() > 100e3 {
            continue;
        }
        let e: f32 = psd[c - half..=c + half].iter().sum();
        if e > best.0 {
            let w: f64 = (c - half..=c + half).map(|k| psd[k] as f64 * freq(k)).sum::<f64>() / e as f64;
            best = (e, w);
        }
    }
    best.1
}

/// The cell on the carrier near `offset_hz`; None without a single BSCH whose CRC holds.
pub fn cell(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Cell> {
    let offset_hz = carrier_centre(iq, fs, offset_hz);
    let s = matched_symbols(&to_tetra_rate(iq, fs, offset_hz));
    let (bursts, _) = analyse_symbols(&s);
    let good: Vec<&Bsch> = bursts.iter().filter_map(|b| b.bsch.as_ref()).collect();
    let mut votes: HashMap<(u16, u16, u8, u8), u32> = HashMap::new();
    for g in &good {
        *votes.entry((g.mcc, g.mnc, g.colour, g.system_code)).or_default() += 1;
    }
    let ((mcc, mnc, colour, system_code), _) = votes.into_iter().max_by_key(|x| x.1)?;
    let sysinfo = bursts.iter().filter_map(|b| b.sysinfo.clone()).next();
    Some(Cell {
        offset_hz,
        bursts: bursts.len() as u32,
        good: good.len() as u32,
        mcc,
        mnc,
        colour,
        system_code,
        sysinfo,
        seconds: (iq.len() as f64 / fs) as f32,
        constellation: constellation(&s),
    })
}

// ---------------------------------------------------------------- synthesis (tests and the demo)

fn conv_encode(info: &[u8]) -> Vec<u8> {
    let mut s = 0usize;
    let mut out = Vec::with_capacity(4 * info.len());
    for &u in info {
        out.extend(outputs(s, u));
        s = ((s << 1) | u as usize) & 0xF;
    }
    out
}

/// Info bits (with room for CRC and tail) → punctured, interleaved, scrambled block of `k` bits.
fn encode_block(info: &[u8], k: usize, a: usize, e: &[u8; 30]) -> Vec<u8> {
    let mut bits = info.to_vec();
    let par = crc16(info);
    bits.extend((0..16).map(|i| (par >> (15 - i) & 1) as u8));
    bits.extend([0u8; 4]);
    let coded = conv_encode(&bits);
    let punct: Vec<u8> = (1..=k).map(|j| coded[8 * ((j - 1) / 3) + PUNCTURE[(j - 1) % 3] - 1]).collect();
    let t = interleave(&punct, k, a);
    let s = scrambler(e, k);
    t.iter().zip(&s).map(|(a, b)| a ^ b).collect()
}

fn put(bits: &mut [u8], at: usize, len: usize, v: u32) {
    for i in 0..len {
        bits[at + i] = (v >> (len - 1 - i) & 1) as u8;
    }
}

/// A cell for the synthesiser.
#[derive(Clone, Debug)]
pub struct SynthCell {
    pub mcc: u16,
    pub mnc: u16,
    pub colour: u8,
    pub main_carrier: u16,
    pub band: u8,
    /// 0: none, 1: +6.25 kHz, 2: −6.25 kHz, 3: +12.5 kHz.
    pub offset: u8,
    pub location_area: u16,
    pub services: u16,
}

/// The bits of one synchronisation burst: frequency correction, BSCH, y, AACH, SYSINFO.
fn sync_burst(c: &SynthCell, timeslot: u8, frame: u8, multiframe: u8, rng: &mut impl FnMut() -> u8) -> Vec<u8> {
    let mut b = vec![0u8; 60];
    put(&mut b, 0, 4, 0);
    put(&mut b, 4, 6, c.colour as u32);
    put(&mut b, 10, 2, (timeslot - 1) as u32);
    put(&mut b, 12, 5, frame as u32);
    put(&mut b, 17, 6, multiframe as u32);
    put(&mut b, 31, 10, c.mcc as u32);
    put(&mut b, 41, 14, c.mnc as u32);
    let sb = encode_block(&b, 120, 11, &[0; 30]);
    let mut s = vec![0u8; 124];
    put(&mut s, 0, 2, 2);
    put(&mut s, 2, 2, 0);
    put(&mut s, 4, 12, c.main_carrier as u32);
    put(&mut s, 16, 4, c.band as u32);
    put(&mut s, 20, 2, c.offset as u32);
    put(&mut s, 22, 3, 0);
    put(&mut s, 28, 3, 5);
    put(&mut s, 31, 4, 2);
    put(&mut s, 82, 14, c.location_area as u32);
    put(&mut s, 96, 16, 0xFFFF);
    put(&mut s, 112, 12, c.services as u32);
    let b2 = encode_block(&s, 216, 101, &e30(c.mcc, c.mnc, c.colour));
    let mut out: Vec<u8> = (0..34).map(|_| rng()).collect();
    out.extend([1u8; 8]);
    out.extend([0u8; 64]);
    out.extend([1u8; 8]);
    out.extend(sb);
    out.extend(Y);
    out.extend((0..30).map(|_| rng()));
    out.extend(b2);
    out
}

/// `seconds` of a continuous TETRA downlink at 144 kS/s: random data with a synchronisation burst every
/// `burst_every_s`, π/4-DQPSK with RRC 0.35.
pub fn synth(c: &SynthCell, seconds: f64, burst_every_s: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut st = seed ^ 0x7E7A;
    let mut rnd = move || {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (st >> 33) as u32
    };
    let n_sym = (seconds * RS) as usize;
    let mut bits: Vec<u8> = (0..2 * n_sym).map(|_| (rnd() & 1) as u8).collect();
    let every = (burst_every_s * RS) as usize * 2;
    let mut k = 0u8;
    let mut at = 1000;
    while at + 600 < bits.len() {
        let burst = sync_burst(c, k % 4 + 1, 18, k % 60 + 1, &mut || (rnd() & 1) as u8);
        bits[at..at + burst.len()].copy_from_slice(&burst);
        k += 1;
        at += every;
    }
    let mut phase = 0f32;
    let mut sym = vec![Complex32::default(); n_sym * SPS];
    for i in 0..n_sym {
        let (b0, b1) = (bits[2 * i], bits[2 * i + 1]);
        let dphi = match (b0, b1) {
            (0, 0) => std::f32::consts::FRAC_PI_4,
            (0, 1) => 3.0 * std::f32::consts::FRAC_PI_4,
            (1, 1) => -3.0 * std::f32::consts::FRAC_PI_4,
            _ => -std::f32::consts::FRAC_PI_4,
        };
        phase += dphi;
        sym[i * SPS] = Complex32::from_polar(SPS as f32, phase);
    }
    let y = convolve_same(&sym, &rrc(0.35, SPS, 8));
    let mut g = seed.wrapping_add(7);
    let mut gauss = move || {
        g = g.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let u = ((g >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
        g = g.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let v = (g >> 11) as f64 / (1u64 << 53) as f64;
        ((-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()) as f32
    };
    y.iter().map(|v| v * 0.3 + Complex32::new(noise * gauss(), noise * gauss())).collect()
}

/// A synthetic capture at any rate: the 144 kS/s downlink resampled to `fs` and moved to `offset_hz`.
pub fn synth_capture(c: &SynthCell, seconds: f64, fs: f64, offset_hz: f64, seed: u64) -> Vec<u8> {
    let x = synth(c, seconds, 0.255, 0.02, seed);
    let g = gcd(fs.round() as u64, FS as u64);
    let mut y = resample_poly(&x, (fs.round() as u64 / g) as usize, (FS as u64 / g) as usize);
    Mixer::new(-offset_hz, fs).process(&mut y);
    y.iter().flat_map(|v| [(v.re * 100.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 100.0).round().clamp(-127.0, 127.0) as i8 as u8]).collect()
}

/// The cell the demo shows: Polish MCC, a public-safety-like network on 425.0125 MHz.
pub fn demo_cell() -> SynthCell {
    SynthCell { mcc: 260, mnc: 9999, colour: 8, main_carrier: 1000, band: 4, offset: 3, location_area: 8, services: 0b1000_0010_0110 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;

    #[test]
    fn block_codes_round_trip() {
        let c = demo_cell();
        let mut r = 0u8;
        let mut rng = || {
            r = r.wrapping_add(37);
            r >> 7
        };
        let b = sync_burst(&c, 2, 18, 33, &mut rng);
        let p = 34 + 80 + 120;
        assert_eq!(&b[p..p + 38], &Y);
        let g = bsch(&b[p - 120..p]).expect("BSCH");
        assert_eq!((g.mcc, g.mnc, g.colour, g.timeslot, g.frame, g.multiframe), (260, 9999, 8, 2, 18, 33));
        let d2 = block2(&b[p + 68..p + 284], &e30(260, 9999, 8)).expect("block 2");
        let si = sysinfo(&d2);
        assert_eq!(si.downlink_mhz, 425.0125);
        assert_eq!(si.location_area, 8);
        assert!(si.services.contains(&"air_encryption"));
    }

    #[test]
    fn synthetic_downlink_decodes() {
        let c = demo_cell();
        let x = synth(&c, 1.5, 0.255, 0.05, 3);
        let (bursts, phase_error) = analyse(&x);
        let good = bursts.iter().filter(|b| b.bsch.is_some()).count();
        assert!(good >= 4, "{good} of {} ({phase_error}°)", bursts.len());
        assert!(bursts.iter().any(|b| b.sysinfo.as_ref().is_some_and(|s| s.location_area == 8)));
        assert!(phase_error < 15.0, "{phase_error}");
    }

    #[test]
    fn the_constellation_and_its_mer() {
        let c = demo_cell();
        let mer = |noise: f32| constellation(&matched_symbols(&synth(&c, 1.5, 0.255, noise, 3))).expect("constellation").mer_db;
        let (clean, noisy) = (mer(0.02), mer(0.15));
        assert!(clean > 22.0 && noisy < clean - 6.0 && noisy > 5.0, "{clean} {noisy}");
        // from a capture, the carrier found by the cell's search
        let iq = cs8_to_complex(&synth_capture(&c, 1.5, 2.28e6, 215.4e3, 4));
        let k = cell(&iq, 2.28e6, 250e3).and_then(|r| r.constellation).expect("cell's constellation");
        assert_eq!((k.modulation, k.dims, k.ideal.len()), ("pi4_dqpsk", 2, 16));
        assert!(k.mer_db > 12.0, "{}", k.mer_db);
    }

    #[test]
    fn decodes_across_seeds_and_rates() {
        let c = demo_cell();
        for seed in 1..5u64 {
            for fs in [2.28e6, 4.56e6, 20e6] {
                let secs = if fs > 5e6 { 0.6 } else { 1.5 };
                let iq = cs8_to_complex(&synth_capture(&c, secs, fs, 215.4e3, seed));
                assert!(cell(&iq, fs, 250e3).is_some(), "seed {seed}, {fs}");
            }
        }
    }

    #[test]
    fn cell_from_a_wider_capture() {
        let c = demo_cell();
        // the sweep only knows the carrier to its 100 kHz bin: the target can be tens of kHz off
        for (fs, off, miss) in [(2.28e6, 212.5e3, 0.0), (4.56e6, -300e3, 35e3), (4.56e6, 250e3, -48e3)] {
            let iq = cs8_to_complex(&synth_capture(&c, 1.5, fs, off, 5));
            let r = cell(&iq, fs, off + miss).expect("cell");
            assert_eq!((r.mcc, r.mnc, r.colour), (260, 9999, 8), "{fs}");
            assert_eq!(r.sysinfo.as_ref().map(|s| s.location_area), Some(8));
        }
    }
}
