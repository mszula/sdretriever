//! ADS-L (EASA's "ADS-L 4 SRD-860", Issue 2, 12/2025): how light aircraft, gliders, paragliders and drones in Europe
//! tell everybody around where they are, once a second, without a licence and in the clear. Read here: the traffic
//! payload, which is an address, a category, the position and how it moves. Nothing in it names a pilot or an
//! operator. A device may be in privacy mode; its address is then a random number for the time it is on, and is not
//! passed on.
//!
//! Three ways on the air, all two-tone FSK with a Gaussian edge and the higher tone for a 1:
//! - M-band, 868.2 and 868.4 MHz in turns: 100 kchip/s, ±50 kHz, Manchester code (01 is a 1);
//! - O-band at the low rate, 869.525 MHz: 38.4 kbit/s, ±12.5 kHz, in the frame of PilotAware's older radios;
//! - O-band at the high rate, 869.525 MHz: 200 kbit/s, ±50 kHz.
//!
//! A packet is a preamble, a sync word of 16 bits, a length, the network header (version, key, kind of check), data
//! in blocks of 32 bits, scrambled with XXTEA under a published key of zeros, and Mode S's CRC-24 or 32 octets of
//! Reed–Solomon parity. FLARM and PilotAware share the channels and the tones with sync words or contents of their
//! own. Those are proprietary: a frame of theirs is counted and nothing in it is looked at.
//!
//! The way in: a short-time spectrum says when a channel is busy, so that a quiet band costs next to nothing. In
//! busy stretches the way the phase turns, chip by chip, is compared with the end of the preamble and the sync word,
//! which works whatever the carrier; what fits is locked to in time, carrier and phase with the whole start of the
//! packet as one long pulse. The rest is read coherently: a Viterbi search over the chips, each compared with the
//! shapes its neighbours leave it.
//!
//! The format is the specification's. Where it contradicts itself (the number of words XXTEA works on, an octet of
//! its example of bit order) the open receivers of the Open Glider Network decided: ogn-tracker's adsl.h and paw.h.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::adsb::crc24;
use crate::filter::lowpass;
use crate::fm::Mixer;

/// One way of sending (subpart C).
struct Link {
    name: &'static str,
    hz: f64,
    baud: f64,
    /// Half the way between the tones, Hz.
    deviation: f64,
    /// The Gaussian filter's bandwidth times the length of a chip.
    bt: f64,
    manchester: bool,
    /// The end of its shortest preamble, as chips.
    preamble: &'static [u8],
    sync: u16,
    /// Decoding rate, at least.
    fs: f64,
    /// Half of the band the signal is looked for in, a carrier's error included, and half of what it takes itself.
    look: f64,
    own: f64,
    /// How well a chip's worth of phase must follow the start: noise gets there once in a million places.
    least: f32,
    /// Half of the band whose power says that something is on, how long it is averaged and what counts.
    gate: (f64, f64, f64),
}

const fn m_band(hz: f64) -> Link {
    Link {
        name: "m",
        hz,
        baud: 100e3,
        deviation: 50e3,
        bt: 0.5,
        manchester: true,
        preamble: &[0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1],
        sync: 0x724B,
        fs: 400e3,
        look: 125e3,
        own: 95e3,
        least: 0.5,
        gate: (90e3, 2e-3, 1.5),
    }
}

static LINKS: [Link; 4] = [
    m_band(868.2e6),
    m_band(868.4e6),
    Link {
        name: "o_low",
        hz: 869.525e6,
        baud: 38.4e3,
        deviation: 12.5e3,
        bt: 1.0,
        manchester: false,
        preamble: &[1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0],
        sync: 0xB42B,
        fs: 200e3,
        look: 75e3,
        own: 35e3,
        least: 0.6,
        gate: (50e3, 4e-3, 1.5),
    },
    Link {
        name: "o_high",
        hz: 869.525e6,
        baud: 200e3,
        deviation: 50e3,
        bt: 0.5,
        manchester: false,
        preamble: &[1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0],
        sync: 0x2DD4,
        fs: 800e3,
        look: 160e3,
        own: 125e3,
        least: 0.55,
        gate: (100e3, 1e-3, 1.8),
    },
];

/// How far a carrier may be from its channel: 20 ppm of the device and the receiver's own error.
const REACH: f64 = 45e3;
/// Half of what a channel takes, and the most a capture can cut off.
const HALF: f64 = 100e3;
/// The noise a signal is compared with to give its SNR: what comes in this much of the band.
const NOISE_HZ: f64 = 100e3;

#[derive(Clone, Debug, Serialize)]
pub struct Aircraft {
    /// Address as sent, six hex digits. Empty when the device is in privacy mode ("random"): the number it sends then
    /// is made up when it is switched on, and is only used here to keep two of them apart.
    pub address: String,
    /// "icao", "flarm", "ogn", "fanet", "random" or "other".
    pub address_kind: &'static str,
    /// "glider", "paraglider" (Issue 1 has hang gliders in it too), "hang_glider", "light", "heavy", "helicopter",
    /// "balloon", "drone", "parachutist" or "other"; None when it does not say.
    pub category: Option<&'static str>,
    pub emergency: bool,
    pub airborne: Option<bool>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// Above the WGS-84 ellipsoid, m.
    pub alt_m: Option<f32>,
    pub speed_ms: Option<f32>,
    pub climb_ms: Option<f32>,
    pub track_deg: Option<f32>,
    pub packets: u32,
    /// Its first and last packet, seconds from the start of the capture.
    pub first_s: f64,
    pub last_s: f64,
    /// Its strongest packet over the noise in 100 kHz, and that one's carrier.
    pub snr_db: f32,
    pub freq_hz: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Who sent a traffic payload; what they said last.
    pub aircraft: Vec<Aircraft>,
    /// ADS-L packets of any kind whose check held.
    pub packets: u32,
    /// When each of them was sent, seconds from the start of the capture.
    pub times: Vec<f64>,
    /// Whole frames of other systems on the same channels (FLARM, PilotAware). With `packets` at zero this is all
    /// that was heard, and no ADS-L.
    pub other: u32,
    pub seconds: f64,
}

/// One packet whose check held.
#[derive(Clone, Debug)]
pub struct Packet {
    /// The start of its sync word, seconds from the start of the capture.
    pub at_s: f64,
    pub freq_hz: f64,
    pub snr_db: f32,
    /// "m", "o_low" or "o_high".
    pub link: &'static str,
    /// "traffic", "status", "traffic_uplink", "fisb_uplink", "remote_id", "diagnostics" (the Open Glider Network's)
    /// or "other"; "foreign" for another system's frame.
    pub kind: &'static str,
    /// Sent on by somebody else than the aircraft.
    pub relayed: bool,
    /// From a traffic payload.
    pub aircraft: Option<Aircraft>,
    /// The sender's table and address, to tell one from another.
    sender: u32,
}

/// Whether any ADS-L channel lies between the two frequencies.
pub fn in_range(lo_hz: f64, hi_hz: f64) -> bool {
    LINKS.iter().any(|l| (lo_hz..=hi_hz).contains(&l.hz))
}

// ---------- what is in a packet ----------

/// XXTEA's mixing function (E.2).
fn mx(z: u32, y: u32, sum: u32, k: u32) -> u32 {
    ((z >> 5 ^ y << 2).wrapping_add(y >> 3 ^ z << 4)) ^ ((sum ^ y).wrapping_add(k ^ z))
}

const DELTA: u32 = 0x9E37_79B9;
/// The specification's number of rounds; the cipher's own rule would give 16 for a traffic payload.
const ROUNDS: u32 = 6;

fn xxtea_encrypt(v: &mut [u32], key: &[u32; 4], rounds: u32) {
    let n = v.len();
    let mut z = v[n - 1];
    for q in 1..=rounds {
        let sum = DELTA.wrapping_mul(q);
        for p in 0..n {
            v[p] = v[p].wrapping_add(mx(z, v[(p + 1) % n], sum, key[p & 3 ^ (sum >> 2 & 3) as usize]));
            z = v[p];
        }
    }
}

fn xxtea_decrypt(v: &mut [u32], key: &[u32; 4], rounds: u32) {
    let n = v.len();
    let mut y = v[0];
    for q in (1..=rounds).rev() {
        let sum = DELTA.wrapping_mul(q);
        for p in (0..n).rev() {
            v[p] = v[p].wrapping_sub(mx(v[(p + n - 1) % n], y, sum, key[p & 3 ^ (sum >> 2 & 3) as usize]));
            y = v[p];
        }
    }
}

/// Runs the cipher over octets, a multiple of four of them, as words with the lowest octet first.
fn on_words(b: &[u8], cipher: impl Fn(&mut [u32], &[u32; 4], u32)) -> Vec<u8> {
    let mut v: Vec<u32> = b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    cipher(&mut v, &[0; 4], ROUNDS);
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The low rate's extra checksum (D.1.2), PilotAware's: over a frame with its checksum it comes to zero.
fn crc8(b: &[u8]) -> u8 {
    b.iter().fold(0x71, |r, b| (0..8).fold(r ^ b, |r, _| r << 1 ^ if r & 0x80 != 0 { 7 } else { 0 }))
}

/// What the low rate sends before the data.
const LOW_HEADER: [u8; 6] = [0, 0, 0, 0, 0x18, 0x71];

/// The Reed–Solomon code of the longer payloads (E.3.2): GF(256) with 1 + x² + x³ + x⁴ + x⁸, 32 parity octets, roots
/// β^121 on, where β = α^11. Shortened: the zeros in front of the data are not sent.
struct ReedSolomon {
    exp: [u8; 255],
    log: [u8; 256],
}

const PARITY: usize = 32;
const FIRST_ROOT: usize = 121;

impl ReedSolomon {
    /// Tables to the base of β, so that the roots follow one another.
    fn new() -> Self {
        let (mut exp, mut log) = ([0u8; 255], [0u8; 256]);
        let mut x = 1u16;
        for i in 0..255 {
            exp[i] = x as u8;
            log[x as usize] = i as u8;
            for _ in 0..11 {
                x = x << 1 ^ if x & 0x80 != 0 { 0x11D } else { 0 };
            }
        }
        Self { exp, log }
    }

    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 { 0 } else { self.pow(self.log[a as usize] as usize + self.log[b as usize] as usize) }
    }

    fn div(&self, a: u8, b: u8) -> u8 {
        if a == 0 { 0 } else { self.pow(self.log[a as usize] as usize + 255 - self.log[b as usize] as usize) }
    }

    fn pow(&self, i: usize) -> u8 {
        self.exp[i % 255]
    }

    /// The value of a polynomial, its lowest term first.
    fn at(&self, p: &[u8], x: u8) -> u8 {
        p.iter().rev().fold(0, |r, &c| self.mul(r, x) ^ c)
    }

    fn parity(&self, data: &[u8]) -> Vec<u8> {
        // the generator, its highest term (1) left out
        let mut g = vec![1u8];
        for i in 0..PARITY {
            let root = self.pow(FIRST_ROOT + i);
            g.push(0);
            for j in (1..g.len()).rev() {
                g[j] ^= self.mul(g[j - 1], root);
            }
        }
        let mut rem = vec![0u8; PARITY];
        for &d in data {
            let f = d ^ rem.remove(0);
            rem.push(0);
            for (r, &c) in rem.iter_mut().zip(&g[1..]) {
                *r ^= self.mul(f, c);
            }
        }
        rem
    }

    /// Puts up to 16 octets right; false when that does not make a word of the code.
    fn correct(&self, word: &mut [u8]) -> bool {
        let n = word.len();
        let syndromes = |w: &[u8]| -> Vec<u8> {
            (0..PARITY).map(|i| w.iter().fold(0, |r, &b| self.mul(r, self.pow(FIRST_ROOT + i)) ^ b)).collect()
        };
        let s = syndromes(word);
        if s.iter().all(|&v| v == 0) {
            return true;
        }
        // Berlekamp–Massey: the polynomial whose roots are the places of the errors
        let (mut c, mut b) = (vec![0u8; PARITY + 1], vec![0u8; PARITY + 1]);
        (c[0], b[0]) = (1, 1);
        let (mut l, mut m, mut last) = (0usize, 1usize, 1u8);
        for i in 0..PARITY {
            let d = (1..=l).fold(s[i], |d, j| d ^ self.mul(c[j], s[i - j]));
            if d == 0 {
                m += 1;
                continue;
            }
            let (old, k) = (c.clone(), self.div(d, last));
            for j in m..=PARITY {
                c[j] ^= self.mul(k, b[j - m]);
            }
            if 2 * l <= i {
                (l, b, last, m) = (i + 1 - l, old, d, 1);
            } else {
                m += 1;
            }
        }
        if l > PARITY / 2 {
            return false;
        }
        let omega: Vec<u8> = (0..PARITY).map(|i| (0..=i.min(l)).fold(0, |r, j| r ^ self.mul(c[j], s[i - j]))).collect();
        // the odd terms, each one lower: the derivative
        let slope: Vec<u8> = (1..=l).map(|j| if j % 2 == 1 { c[j] } else { 0 }).collect();
        for (at, v) in word.iter_mut().enumerate() {
            let e = n - 1 - at;
            let inv = self.pow(255 - e);
            if self.at(&c[..=l], inv) == 0 {
                let d = self.at(&slope, inv);
                if d == 0 {
                    return false;
                }
                // Forney, with the first root's place
                let k = self.pow(e * (256 - FIRST_ROOT));
                *v ^= self.mul(k, self.div(self.at(&omega, inv), d));
            }
        }
        syndromes(word).iter().all(|&v| v == 0)
    }
}

/// `len` bits from bit `at` on: the lowest bit of the first octet is bit 0 (B.3).
fn field(b: &[u8], at: usize, len: usize) -> u32 {
    (0..len).fold(0, |v, i| v | ((b[(at + i) / 8] >> ((at + i) % 8) & 1) as u32) << i)
}

/// The network packet's data, unscrambled, and its version; the check has held then.
fn network(b: &[u8], code: &ReedSolomon) -> Option<(u8, Option<Vec<u8>>)> {
    let head = *b.first()?;
    let mut b = b.to_vec();
    let check = if head & 0x80 == 0 { 3 } else { PARITY };
    let len = b.len().checked_sub(1 + check).filter(|n| *n >= 8 && n % 4 == 0)?;
    let good = if check == 3 { crc24(&b) == 0 } else { b.len() <= 255 && code.correct(&mut b) };
    if !good {
        return None;
    }
    let data = &b[1..1 + len];
    let data = match b[0] >> 5 & 3 {
        0 => Some(on_words(data, xxtea_decrypt)),
        3 => Some(data.to_vec()),
        // keys that are not published
        _ => None,
    };
    Some((b[0] & 15, data))
}

/// A value whose first two bits scale the other `n` (G.1.6).
fn expand(v: u32, n: u32) -> u32 {
    ((v & ((1 << n) - 1)) + (1 << n) << (v >> n)) - (1 << n)
}

/// A coordinate that is not known.
const NO_FIX: u32 = 0x80_0000;

/// What the data say, in a packet with nothing yet about when and how it came.
fn presentation(version: u8, data: Option<&[u8]>) -> Packet {
    let (kind, link) = ("other", "");
    let mut p = Packet { at_s: 0.0, freq_hz: 0.0, snr_db: 0.0, link, kind, relayed: false, aircraft: None, sender: 0 };
    // versions 0 and 1 are the two issues of the specification
    let Some(d) = data.filter(|_| version < 2) else { return p };
    p.kind = match d[0] {
        2 => "traffic",
        3 => "status",
        4 => "traffic_uplink",
        5 => "fisb_uplink",
        6 => "remote_id",
        66 => "diagnostics",
        _ => "other",
    };
    p.sender = field(d, 8, 30);
    p.relayed = d[4] & 0x80 != 0;
    if p.kind == "traffic" && d.len() >= 20 {
        p.aircraft = Some(traffic(p.sender, &d[5..]));
    }
    p
}

/// The traffic payload (G.1).
fn traffic(sender: u32, b: &[u8]) -> Aircraft {
    let address_kind = match sender & 63 {
        0 => "random",
        5 => "icao",
        6 => "flarm",
        7 => "ogn",
        8 => "fanet",
        _ => "other",
    };
    let category = match field(b, 8, 5) {
        0 => None,
        // ultralights and gyrocopters with them
        1 | 6 | 10 => Some("light"),
        // from 7 t up
        2 => Some("heavy"),
        3 | 15 => Some("helicopter"),
        4 => Some("glider"),
        5 => Some("balloon"),
        // paramotors with them
        7 | 17 => Some("paraglider"),
        8 => Some("parachutist"),
        // the three categories of unmanned aircraft, and model planes
        11..=14 => Some("drone"),
        16 => Some("hang_glider"),
        _ => Some("other"),
    };
    let (lat, lon) = (field(b, 16, 24), field(b, 40, 24));
    let degrees = |v: u32, per_degree: f64| ((v as i32) << 8 >> 8) as f64 / per_degree;
    let place = (lat != NO_FIX && lon != NO_FIX).then(|| (degrees(lat, 93206.0), degrees(lon, 46603.0)));
    let (speed, alt, climb) = (field(b, 64, 8), field(b, 72, 14), field(b, 86, 9));
    let sign = if climb & 0x100 != 0 { -0.125 } else { 0.125 };
    Aircraft {
        address: if address_kind == "random" { String::new() } else { format!("{:06X}", sender >> 6) },
        address_kind,
        category,
        emergency: (2..=6).contains(&field(b, 13, 3)),
        airborne: match field(b, 6, 2) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        },
        lat: place.map(|p| p.0),
        lon: place.map(|p| p.1),
        alt_m: (alt != 0x3FFF).then(|| expand(alt, 12) as f32 - 320.0),
        speed_ms: (speed != 0xFF).then(|| expand(speed, 6) as f32 * 0.25),
        climb_ms: (climb != 0x1FF).then(|| expand(climb & 0xFF, 6) as f32 * sign),
        // without a speed there is no direction
        track_deg: (speed != 0 && speed != 0xFF).then(|| field(b, 95, 9) as f32 * 360.0 / 512.0),
        packets: 1,
        first_s: 0.0,
        last_s: 0.0,
        snr_db: 0.0,
        freq_hz: 0.0,
    }
}

// ---------- when a channel is busy ----------

/// A channel's power over time.
struct Activity {
    /// Samples of the capture in a slice.
    hop: usize,
    /// Running sum of the slices' power.
    sum: Vec<f64>,
    /// A slice of noise, and the width it was taken over, Hz.
    floor: f64,
    width: f64,
}

/// The power around each link's channel, a slice about every 60 µs.
fn activity(len: usize, fs: f64, center_hz: f64, links: &[&Link], read: &impl Fn(usize, &mut [Complex32])) -> Vec<Activity> {
    let n = ((fs / 20e3) as usize).next_power_of_two();
    let bin = fs / n as f64;
    let fft = FftPlanner::new().plan_fft_forward(n);
    let window: Vec<f32> = (0..n).map(|i| (std::f64::consts::PI * i as f64 / n as f64).sin().powi(2) as f32).collect();
    let last = n as isize / 2 - 1;
    let to_bin = |hz: f64| (((hz - center_hz) / bin).round() as isize).clamp(-last, last);
    let bins: Vec<(isize, isize)> = links.iter().map(|l| (to_bin(l.hz - l.gate.0), to_bin(l.hz + l.gate.0))).collect();
    let mut sums = vec![vec![0f64]; links.len()];
    let mut x = vec![Complex32::default(); 64 * n];
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    for at in (0..len / n).step_by(64) {
        let x = &mut x[..(len / n - at).min(64) * n];
        read(at * n, x);
        for s in x.chunks_exact_mut(n) {
            for (v, w) in s.iter_mut().zip(&window) {
                *v *= *w;
            }
        }
        fft.process_with_scratch(x, &mut scratch);
        for s in x.chunks_exact(n) {
            for (sum, &(a, b)) in sums.iter_mut().zip(&bins) {
                let p: f32 = (a..=b).map(|k| s[k.rem_euclid(n as isize) as usize].norm_sqr()).sum();
                sum.push(sum[sum.len() - 1] + p as f64);
            }
        }
    }
    sums.into_iter()
        .zip(&bins)
        .map(|(sum, &(a, b))| {
            // the quieter part of the time, a millisecond at a time
            let w = ((1e-3 * fs / n as f64).ceil() as usize).min(sum.len() - 1).max(1);
            let mut quiet: Vec<f64> = (w..sum.len()).step_by(w).map(|i| (sum[i] - sum[i - w]) / w as f64).collect();
            quiet.sort_by(f64::total_cmp);
            let floor = quiet.get(quiet.len() / 5).copied().unwrap_or(0.0).max(1e-12);
            Activity { hop: n, sum, floor, width: (b - a + 1) as f64 * bin }
        })
        .collect()
}

impl Activity {
    /// Stretches of the capture with a signal in the channel, in samples, a little wider than the signal.
    fn busy(&self, fs: f64, (_, seconds, level): (f64, f64, f64)) -> Vec<(usize, usize)> {
        let w = (seconds * fs / self.hop as f64).ceil() as usize;
        let mut out: Vec<(usize, usize)> = Vec::new();
        for i in 0..(self.sum.len() - 1).saturating_sub(w) {
            if self.sum[i + w] - self.sum[i] < level * self.floor * w as f64 {
                continue;
            }
            let (a, b) = (i.saturating_sub(w) * self.hop, (i + 2 * w) * self.hop);
            match out.last_mut() {
                Some(r) if a <= r.1 => r.1 = b,
                _ => out.push((a, b)),
            }
        }
        out
    }

    /// What came between two samples of the capture over the noise in `NOISE_HZ`, dB.
    fn snr_db(&self, from: f64, to: f64) -> f32 {
        let last = self.sum.len() - 1;
        let a = ((from / self.hop as f64).ceil().max(0.0) as usize).min(last - 1);
        let b = ((to / self.hop as f64) as usize).clamp(a + 1, last);
        let p = (self.sum[b] - self.sum[a]) / (b - a) as f64;
        (10.0 * ((p / self.floor - 1.0).max(0.01) * self.width / NOISE_HZ).log10()) as f32
    }
}

// ---------- from a channel to octets ----------

/// A chip takes one of eight shapes, by the chips before and after it.
struct Shapes {
    /// The signal within a chip, its phase zero at the start; conjugated, a row for each step through the chip.
    wave: Vec<[Complex32; 8]>,
    /// How far the phase goes in a chip.
    turn: [f32; 8],
}

const STEPS: usize = 64;

/// What is left of an edge `x` chips after it: the tail of a Gaussian, to a hundredth.
fn tail(x: f64, bt: f64) -> f64 {
    // the filter's impulse response has a standard deviation of √ln2 / (2π·BT) chips
    let sigma = 2f64.ln().sqrt() / (2.0 * std::f64::consts::PI * bt);
    1.0 / (1.0 + (1.702 * x / sigma).exp())
}

/// The frequency at `x` of the way through a chip of value `cur`, in deviations.
fn tone(prev: f64, cur: f64, next: f64, x: f64, bt: f64) -> f64 {
    cur + (prev - cur) * tail(x, bt) + (next - cur) * tail(1.0 - x, bt)
}

impl Shapes {
    fn new(link: &Link) -> Self {
        let mut wave = vec![[Complex32::default(); 8]; STEPS];
        let turn = std::array::from_fn(|shape| {
            let level = |bit: usize| if shape >> bit & 1 == 1 { 1.0 } else { -1.0 };
            let most = 2.0 * std::f64::consts::PI * link.deviation / link.baud / STEPS as f64;
            let mut phase = 0f64;
            for (i, w) in wave.iter_mut().enumerate() {
                let x = (i as f64 + 0.5) / STEPS as f64;
                let step = most * tone(level(2), level(1), level(0), x, link.bt);
                w[shape] = Complex32::from_polar(1.0, -(phase + step / 2.0) as f32);
                phase += step;
            }
            phase as f32
        });
        Self { wave, turn }
    }

    /// The chip that starts at `t` against each of its shapes.
    fn against(&self, x: &[Complex32], t: f64, sps: f64) -> Option<[Complex32; 8]> {
        let mut c = [Complex32::default(); 8];
        for n in t.ceil().max(0.0) as usize..(t + sps).ceil().max(0.0) as usize {
            let v = *x.get(n)?;
            let row = &self.wave[(((n as f64 - t) / sps * STEPS as f64) as usize).min(STEPS - 1)];
            for (c, w) in c.iter_mut().zip(row) {
                *c += v * w;
            }
        }
        Some(c)
    }
}

/// Where a packet starts, as its whole start says.
#[derive(Clone, Copy, Debug)]
struct Lock {
    /// Its first known chip, in samples, and the length of a chip.
    t: f64,
    sps: f64,
    carrier: f64,
    /// A chip's correlation with its right shape once the phase of those before it is taken out.
    level: Complex32,
    /// How much of the power around it is the known start.
    share: f32,
}

/// How the phase turns, a chip's worth from each sample on: the products of samples a quarter of the way between the
/// tones apart in time, which puts the tones a right angle to either side of what the carrier does.
struct Look {
    turn: Vec<Complex32>,
    /// Running sums of it and of its power, to know both over any stretch.
    sums: Vec<(f64, f64, f64)>,
}

impl Look {
    /// The power from sample `a` to `b` that is not in the mean.
    fn swing(&self, a: usize, b: usize) -> f32 {
        let (p, q, n) = (self.sums[a], self.sums[b], (b - a) as f64);
        ((q.2 - p.2) - ((q.0 - p.0).powi(2) + (q.1 - p.1).powi(2)) / n).max(1e-30) as f32
    }
}

/// A link's receiver at its own rate.
struct Receiver {
    link: &'static Link,
    fs: f64,
    /// The end of the preamble and the sync word, in chips, and where each of them starts, in whole samples.
    lead: Vec<u8>,
    at: Vec<usize>,
    /// What `Look` has for each of the lead's chips, less their mean: a bare carrier is nothing then.
    expected: Vec<Complex32>,
    shapes: Shapes,
}

/// Octets as chips.
fn chips(link: &Link, octets: &[u8]) -> Vec<u8> {
    let bits = octets.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1));
    bits.flat_map(|b| if link.manchester { vec![1 - b, b] } else { vec![b] }).collect()
}

/// The share of a survivor's idea of the phase that a chip replaces.
const FOLLOW: f32 = 0.12;

impl Receiver {
    fn new(link: &'static Link, fs: f64) -> Self {
        let lead = [link.preamble, &chips(link, &link.sync.to_be_bytes())].concat();
        // room for the longest search ahead and for a frame of another system
        let at: Vec<usize> = (0..1000).map(|k| (k as f64 * fs / link.baud).round() as usize).collect();
        let mut r = Self { link, fs, lead, at, expected: Vec::new(), shapes: Shapes::new(link) };
        let look = r.look(&modulate(link, &[&r.lead[..], &[0, 1]].concat(), fs, 0.0, 0.0, 1.0));
        r.expected = r.at[..r.lead.len()].iter().map(|&i| look.turn[i]).collect();
        let mean = r.expected.iter().sum::<Complex32>() / r.lead.len() as f32;
        r.expected.iter_mut().for_each(|v| *v -= mean);
        r
    }

    /// Between the two samples whose phases are compared.
    fn apart(&self) -> usize {
        (self.fs / self.link.deviation / 4.0).round() as usize
    }

    fn sps(&self, carrier: f64) -> f64 {
        // the carrier and the chips come from one crystal
        self.fs / (self.link.baud * (1.0 + carrier / self.link.hz))
    }

    fn look(&self, x: &[Complex32]) -> Look {
        let n = (self.fs / self.link.baud).round() as usize;
        let d = self.apart();
        // each product belongs to the middle of its two samples
        let at = |i: usize| if i + d < x.len() { x[i + d] * x[i].conj() } else { Complex32::default() };
        let z: Vec<Complex32> = (0..x.len()).map(|i| if i < d / 2 { Complex32::default() } else { at(i - d / 2) }).collect();
        let turn: Vec<Complex32> = z.windows(n).map(|w| w.iter().sum()).collect();
        let mut sums = Vec::with_capacity(turn.len() + 1);
        let mut sum = (0f64, 0f64, 0f64);
        sums.push(sum);
        for v in &turn {
            sum = (sum.0 + v.re as f64, sum.1 + v.im as f64, sum.2 + v.norm_sqr() as f64);
            sums.push(sum);
        }
        Look { turn, sums }
    }

    /// How well the phase from sample `i` on follows some of the lead's chips, 1 at the best, and by how much a
    /// carrier turns it.
    fn fit(&self, look: &Look, i: usize, part: std::ops::Range<usize>) -> (f32, Complex32) {
        let (from, to) = (i + self.at[part.start], i + self.at[part.end]);
        let turn = &look.turn[from..to];
        let (mut sum, mut all) = (Complex32::default(), 0f32);
        for (e, at) in self.expected[part.clone()].iter().zip(&self.at[part.clone()]) {
            sum += turn[i + at - from] * e.conj();
            all += e.norm_sqr();
        }
        let power = look.swing(from, to) * part.len() as f32 / (to - from) as f32;
        (sum.norm() / (power * all).sqrt(), sum)
    }

    /// The part of `x` from `t` on, a few chips more before it, with `carrier` at zero: and `t` in it.
    fn cut(&self, x: &[Complex32], t: f64, chips: usize, carrier: f64) -> (Vec<Complex32>, f64) {
        let sps = self.sps(carrier);
        let a = (t - 4.0 * sps).max(0.0) as usize;
        let b = ((t + (chips as f64 + 4.0) * sps) as usize).min(x.len());
        let mut y = x[a.min(b)..b].to_vec();
        Mixer::new(carrier, self.fs).process(&mut y);
        (y, t - a as f64)
    }

    /// The lead chip by chip from `t` on, the phase it should have by then taken out. Its last chip waits for what
    /// comes after it.
    fn known(&self, y: &[Complex32], t: f64, sps: f64) -> Option<Vec<Complex32>> {
        let mut phase = 0f32;
        (0..self.lead.len() - 1)
            .map(|k| {
                let before = if k > 0 { self.lead[k - 1] } else { 1 - self.lead[0] };
                let shape = (before << 2 | self.lead[k] << 1 | self.lead[k + 1]) as usize;
                let c = self.shapes.against(y, t + k as f64 * sps, sps)?[shape] * Complex32::from_polar(1.0, -phase);
                phase += self.shapes.turn[shape];
                Some(c)
            })
            .collect()
    }

    /// Time and carrier near the place that the phase gave, for each carrier that would turn it that much.
    fn locks(&self, x: &[Complex32], t: f64, turn: Complex32) -> Option<Lock> {
        let every = self.fs / self.apart() as f64;
        let carrier = turn.arg() as f64 / (2.0 * std::f64::consts::PI) * every;
        let near = (-1..=1).map(|k| carrier + k as f64 * every).filter(|f| f.abs() < REACH + 5e3);
        near.filter_map(|f| self.lock(x, t, f)).max_by(|a, b| a.share.total_cmp(&b.share))
    }

    /// Finds time and carrier with the whole lead as one pulse.
    fn lock(&self, x: &[Complex32], t: f64, carrier: f64) -> Option<Lock> {
        let n = self.lead.len();
        let (mut t, mut carrier) = (t, carrier);
        let (mut level, mut share) = (Complex32::default(), 0f32);
        // cycles a chip: first as far as noise may have put the phase off (0.4 rad), in steps of half the pulse's own
        // resolution, then around the best
        let wide = 0.25 * self.link.deviation / self.link.baud;
        let rounds = [(1.0 / 8.0, 7, 0.5 / n as f64, (wide * 2.0 * n as f64).ceil() as i32), (1.0 / 40.0, 4, 0.06 / n as f64, 6)];
        for (dt, times, df, tones) in rounds {
            let sps = self.sps(carrier);
            let (y, at) = self.cut(x, t, n, carrier);
            let mut best = (0f32, 0.0, 0.0);
            for q in -times..=times {
                let place = at + q as f64 * dt * sps;
                if place < 0.0 {
                    continue;
                }
                let z = self.known(&y, place, sps)?;
                for w in -tones..=tones {
                    let f = w as f64 * df;
                    let step = Complex32::from_polar(1.0, (-2.0 * std::f64::consts::PI * f) as f32);
                    let mut turn = Complex32::new(1.0, 0.0);
                    let sum: Complex32 = z.iter().map(|&v| { let r = v * turn; turn *= step; r }).sum();
                    if sum.norm_sqr() > best.0 {
                        best = (sum.norm_sqr(), q as f64 * dt * sps, f);
                        level = sum / z.len() as f32;
                        let samples = z.len() as f64 * sps;
                        let around = &y[place as usize..((place + samples) as usize).min(y.len())];
                        let power = around.iter().map(|v| v.norm_sqr()).sum::<f32>();
                        share = best.0 / (power * samples as f32).max(1e-20);
                    }
                }
            }
            t += best.1;
            carrier += best.2 * self.link.baud;
        }
        // of the power in the band this much is the known pulse; noise has a hundredth
        (share > 0.2 && carrier.abs() < REACH + 5e3).then_some(Lock { t, sps: self.sps(carrier), carrier, level, share })
    }

    /// The likeliest `n` chips after the lead.
    fn chips(&self, y: &[Complex32], lock: &Lock, n: usize) -> Option<Vec<u8>> {
        #[derive(Clone, Copy)]
        struct Path {
            score: f32,
            phase: f32,
            level: Complex32,
        }
        // a state is the last two chips. The lead's last chip comes first: what follows it shapes its end
        let known = self.lead.len();
        let mut paths = [None; 4];
        let mut phase = 0f32;
        for k in 0..known - 1 {
            let before = if k > 0 { self.lead[k - 1] } else { 1 - self.lead[0] };
            phase += self.shapes.turn[(before << 2 | self.lead[k] << 1 | self.lead[k + 1]) as usize];
        }
        paths[(self.lead[known - 2] << 1 | self.lead[known - 1]) as usize] = Some(Path { score: 0.0, phase, level: lock.level });
        let mut back: Vec<[u8; 4]> = Vec::with_capacity(n + 1);
        for k in 0..=n {
            let Some(c) = self.shapes.against(y, lock.t + (known - 1 + k) as f64 * lock.sps, lock.sps) else {
                if k < n {
                    return None;
                }
                break;
            };
            let mut next: [Option<Path>; 4] = [None; 4];
            let mut from = [0u8; 4];
            for s in 0..4 {
                let Some(p) = paths[s] else { continue };
                for chip in 0..2 {
                    // the second half of a bit in Manchester code is the other one than the first
                    if self.link.manchester && k % 2 == 1 && chip == s & 1 {
                        continue;
                    }
                    let shape = s << 1 | chip;
                    let v = c[shape] * Complex32::from_polar(1.0, -p.phase);
                    let score = p.score + (v * p.level.conj()).re / p.level.norm().max(1e-20);
                    let to = shape & 3;
                    if next[to].is_none_or(|o| score > o.score) {
                        let level = p.level + (v - p.level) * FOLLOW;
                        next[to] = Some(Path { score, phase: p.phase + self.shapes.turn[shape], level });
                        from[to] = (s >> 1) as u8;
                    }
                }
            }
            paths = next;
            back.push(from);
        }
        let score = |s: &usize| paths[*s].map_or(f32::MIN, |p| p.score);
        let mut s = (0..4).max_by(|a, b| score(a).total_cmp(&score(b)))?;
        let mut out = vec![0; back.len()];
        for (k, from) in back.iter().enumerate().rev() {
            out[k] = (s & 1) as u8;
            s = (from[s] as usize) << 1 | s >> 1;
        }
        out.truncate(n);
        Some(out)
    }

    fn octets(&self, y: &[Complex32], lock: &Lock, n: usize) -> Option<Vec<u8>> {
        let each = if self.link.manchester { 2 } else { 1 };
        let c = self.chips(y, lock, 8 * each * n)?;
        // in Manchester code a bit's second chip is its value
        Some(c.chunks_exact(8 * each).map(|c| c.iter().skip(each - 1).step_by(each).fold(0, |b, v| b << 1 | v)).collect())
    }

    /// The packet behind a lock, and how many octets it takes after the sync word.
    fn packet(&self, x: &[Complex32], lock: &Lock, code: &ReedSolomon) -> Option<(Packet, usize)> {
        let each = if self.link.manchester { 16 } else { 8 };
        let read = |n: usize| {
            let (y, t) = self.cut(x, lock.t, self.lead.len() + n * each + 1, lock.carrier);
            // what is next to it stays out
            let taps = 4 * (self.fs / self.link.own) as usize + 1;
            let edge = vec![Complex32::default(); taps / 2];
            let mut z = Vec::with_capacity(y.len());
            fir(&[&edge[..], &y, &edge].concat(), &lowpass(taps, self.link.own, self.fs), 1, &mut z);
            self.octets(&z, &Lock { t, ..*lock }, n)
        };
        if self.link.name == "o_low" {
            let b = read(LOW_HEADER.len() + 25)?;
            let (head, data) = b.split_at(LOW_HEADER.len());
            if let Some((version, data)) = network(&data[..24], code) {
                return Some((presentation(version, data.as_deref()), b.len()));
            }
            // PilotAware's own
            let foreign = head == LOW_HEADER && crc8(data) == 0;
            return foreign.then(|| (Packet { kind: "foreign", ..presentation(0, None) }, b.len()));
        }
        // a traffic payload is 24 octets; what is longer is read again
        let mut b = read(25)?;
        let len = b[0] as usize;
        let check = if b[1] & 0x80 == 0 { 3 } else { PARITY };
        if len < 9 + check || (len - 1 - check) % 4 != 0 {
            return None;
        }
        if len > 24 {
            b = read(1 + len)?;
        }
        let (version, data) = network(b.get(1..1 + len)?, code)?;
        Some((presentation(version, data.as_deref()), 1 + len))
    }

    /// A frame of another system that starts like the M-band's: the same preamble, another sync word, and every bit
    /// of `FOREIGN` octets in good Manchester code. Those are not even put together.
    fn foreign(&self, look: &Look, i: usize) -> Option<(usize, f64)> {
        let start = self.link.preamble.len();
        let chips = start + 16 * FOREIGN;
        if !self.link.manchester || i + self.at[chips] >= look.turn.len() {
            return None;
        }
        let (fit, turn) = self.fit(look, i, 0..start);
        if fit < 0.8 {
            return None;
        }
        let one = |k: usize| (look.turn[i + self.at[start + k]] * turn.conj()).im > 0.0;
        // two bits early the preamble nearly fits as well, so every chip of it has to
        if (0..start).any(|k| ((look.turn[i + self.at[k]] * turn.conj()).im > 0.0) != (self.lead[k] == 1)) {
            return None;
        }
        let good = (0..8 * FOREIGN).filter(|&k| one(2 * k) != one(2 * k + 1)).count();
        let same = (0..32).filter(|&k| one(k) == (self.lead[start + k] == 1)).count();
        let carrier = turn.arg() as f64 / (2.0 * std::f64::consts::PI) * self.fs / self.apart() as f64;
        (good * 100 >= 8 * FOREIGN * 97 && same < 24).then_some((self.at[chips], carrier))
    }

    /// Every packet in a stretch: with where its sync word starts and where it ends, in samples, and its carrier.
    fn packets(&self, x: &[Complex32], code: &ReedSolomon) -> Vec<(Packet, f64, f64, f64)> {
        let look = self.look(x);
        let n = self.lead.len();
        let start = self.link.preamble.len();
        let sps = self.fs / self.link.baud;
        // the preamble alone, a few chips early, looks like the start as well: the best place is looked for so far on
        let ahead = if self.link.manchester { 4 } else { 16 };
        let last = x.len().saturating_sub(self.at[n + ahead + 2]);
        // a quarter of a chip to either side still fits well
        let step = (sps / 2.0) as usize;
        let mut out = Vec::new();
        let mut i = 0;
        while i < last {
            // the preamble first, which rules out most places
            let preamble = self.fit(&look, i, 0..start).0;
            if preamble < 0.5 * self.link.least || self.fit(&look, i, 0..n).0 < self.link.least {
                match if preamble > 0.6 { (i..i + step).find_map(|j| self.foreign(&look, j)) } else { None } {
                    Some((len, carrier)) => {
                        let t = (i + self.at[start]) as f64;
                        out.push((Packet { kind: "foreign", ..presentation(0, None) }, t, (i + len) as f64, carrier));
                        i += len;
                    }
                    None => i += step,
                }
                continue;
            }
            let places = (i.saturating_sub(step)..=i + (ahead as f64 * sps) as usize).map(|j| (j, self.fit(&look, j, 0..n)));
            let Some((j, (_, turn))) = places.max_by(|a, b| a.1.0.total_cmp(&b.1.0)) else { break };
            let got = self.locks(x, j as f64, turn).and_then(|l| Some((self.packet(x, &l, code)?, l)));
            match got {
                Some(((p, octets), l)) => {
                    let sync = l.t + start as f64 * l.sps;
                    let end = l.t + (n + octets * if self.link.manchester { 16 } else { 8 }) as f64 * l.sps;
                    out.push((p, sync, end, l.carrier));
                    i = (end as usize).max(i + 1);
                }
                None => i = j.max(i) + step + 1,
            }
        }
        out
    }
}

/// How much of another system's frame has to be in order; FLARM's has 29 octets after the preamble.
const FOREIGN: usize = 27;

/// Every `every`-th sample of a filter's output where the whole of it lies on `x`. It has four times something and one
/// taps.
fn fir(x: &[Complex32], h: &[f32], every: usize, out: &mut Vec<Complex32>) {
    for w in x.windows(h.len()).step_by(every) {
        // four sums side by side, which the compiler can do at once
        let mut part = [Complex32::default(); 4];
        for (v, c) in w.chunks_exact(4).zip(h.chunks_exact(4)) {
            for m in 0..4 {
                part[m] += v[m] * c[m];
            }
        }
        out.push(part[0] + part[1] + part[2] + part[3] + w[h.len() - 1] * h[h.len() - 1]);
    }
}

/// A stretch around a link's channel at its own rate, and the first sample's place in the capture.
fn baseband(
    (from, to): (usize, usize),
    fs: f64,
    offset: f64,
    link: &Link,
    read: &impl Fn(usize, &mut [Complex32]),
) -> (Vec<Complex32>, f64, f64) {
    let dec = ((fs / link.fs) as usize).max(1);
    let f1 = fs / dec as f64;
    let mut mixer = Mixer::new(offset, fs);
    // steep enough for what the second filter lets through
    let h = lowpass(8 * dec + 1, 0.5 * f1, fs);
    let mut y = vec![Complex32::default(); SECOND / 2];
    let mut buf: Vec<Complex32> = Vec::new();
    for at in (from..to).step_by(1 << 16) {
        let n = buf.len();
        buf.resize(n + (to - at).min(1 << 16), Complex32::default());
        read(at, &mut buf[n..]);
        mixer.process(&mut buf[n..]);
        let done = y.len();
        fir(&buf, &h, dec, &mut y);
        buf.drain(..(y.len() - done) * dec);
    }
    y.resize(y.len() + SECOND / 2, Complex32::default());
    let mut out = Vec::with_capacity(y.len());
    fir(&y, &lowpass(SECOND, link.look, f1), 1, &mut out);
    (out, f1, (from + 4 * dec) as f64)
}

/// The second filter's taps.
const SECOND: usize = 33;

/// Every packet of `len` samples that `read` hands out on request.
fn all_packets(len: usize, fs: f64, center_hz: f64, read: impl Fn(usize, &mut [Complex32])) -> Vec<Packet> {
    let fits = |l: &&Link| (l.hz - center_hz).abs() + HALF <= fs / 2.0 && fs >= l.fs;
    let links: Vec<&'static Link> = LINKS.iter().filter(fits).collect();
    if links.is_empty() || (len as f64) < 5e-3 * fs {
        return Vec::new();
    }
    let code = ReedSolomon::new();
    let mut out = Vec::new();
    for (link, activity) in links.iter().zip(activity(len, fs, center_hz, &links, &read)) {
        for (a, b) in activity.busy(fs, link.gate) {
            let (x, f1, first) = baseband((a, b.min(len)), fs, link.hz - center_hz, link, &read);
            for (p, from, to, carrier) in Receiver::new(link, f1).packets(&x, &code) {
                let sample = |t: f64| first + t / f1 * fs;
                let (at_s, freq_hz) = (sample(from) / fs, link.hz + carrier);
                out.push(Packet { at_s, freq_hz, snr_db: activity.snr_db(sample(from), sample(to)), link: link.name, ..p });
            }
        }
    }
    out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    out
}

/// Every packet in a cs8 capture centred on `center_hz`, one by one.
pub fn packets_cs8(cs8: &[u8], fs: f64, center_hz: f64) -> Vec<Packet> {
    all_packets(cs8.len() / 2, fs, center_hz, |at, out| {
        for (v, b) in out.iter_mut().zip(cs8[2 * at..].chunks_exact(2)) {
            *v = Complex32::new(b[0] as i8 as f32 / 128.0, b[1] as i8 as f32 / 128.0);
        }
    })
}

/// Packets by sender.
fn report(packets: Vec<Packet>, seconds: f64) -> Option<Report> {
    let mut found: Vec<(u32, Aircraft)> = Vec::new();
    let other = packets.iter().filter(|p| p.kind == "foreign").count() as u32;
    for p in &packets {
        let Some(new) = &p.aircraft else { continue };
        let mut new = Aircraft { first_s: p.at_s, last_s: p.at_s, snr_db: p.snr_db, freq_hz: p.freq_hz, ..new.clone() };
        match found.iter_mut().find(|(sender, _)| *sender == p.sender) {
            Some((_, a)) => {
                (new.first_s, new.packets) = (a.first_s, a.packets + 1);
                if a.snr_db > new.snr_db {
                    (new.snr_db, new.freq_hz) = (a.snr_db, a.freq_hz);
                }
                if new.lat.is_none() {
                    (new.lat, new.lon) = (a.lat, a.lon);
                }
                *a = new;
            }
            None => found.push((p.sender, new)),
        }
    }
    let times: Vec<f64> = packets.iter().filter(|p| p.kind != "foreign").map(|p| p.at_s).collect();
    let aircraft = found.into_iter().map(|f| f.1).collect();
    (!packets.is_empty()).then(|| Report { aircraft, packets: times.len() as u32, times, other, seconds })
}

/// Aircraft on every ADS-L channel inside a capture centred on `center_hz`. None when nothing was heard; when it was
/// only other systems', `packets` is zero.
pub fn scan(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    let packets = all_packets(iq.len(), fs, center_hz, |at, out| out.copy_from_slice(&iq[at..at + out.len()]));
    report(packets, iq.len() as f64 / fs)
}

/// The same straight from a monitor's cs8 (seconds of it as floats would be too much memory).
pub fn scan_cs8(cs8: &[u8], fs: f64, center_hz: f64) -> Option<Report> {
    report(packets_cs8(cs8, fs, center_hz), cs8.len() as f64 / 2.0 / fs)
}

// ---------- a synthetic transmitter, for tests and the demo ----------

/// What an aircraft says of itself, in the specification's own numbers where it has them.
#[derive(Clone, Debug)]
pub struct Flight {
    /// Address mapping table (F.2.2): 0 privacy, 5 ICAO, 6 FLARM, 7 OGN, 8 FANET.
    pub table: u8,
    pub address: u32,
    /// G.1.3.
    pub category: u8,
    /// G.1.2 and G.1.4.
    pub state: u8,
    pub emergency: u8,
    pub place: Option<(f64, f64)>,
    pub alt_m: f64,
    pub speed_ms: f64,
    pub climb_ms: f64,
    pub track_deg: f64,
}

/// The inverse of `expand`.
fn squeeze(v: u32, n: u32) -> u32 {
    let e = (0..4).rev().find(|e| v + (1 << n) >= 1 << (n + e)).unwrap_or(0);
    e << n | (v + (1 << n) - (1 << (n + e))) >> e
}

/// Fields as (value, bits) from the lowest bit on.
fn pack(fields: &[(u32, usize)]) -> Vec<u8> {
    let mut out = vec![0u8; fields.iter().map(|f| f.1).sum::<usize>().div_ceil(8)];
    let mut at = 0;
    for &(v, len) in fields {
        for i in 0..len {
            out[(at + i) / 8] |= ((v >> i & 1) as u8) << ((at + i) % 8);
        }
        at += len;
    }
    out
}

/// The header of the data: the payload's type and the sender.
pub fn header(kind: u8, table: u8, address: u32) -> Vec<u8> {
    pack(&[(kind as u32, 8), (table as u32, 6), (address, 24), (0, 2)])
}

impl Flight {
    /// The traffic payload with its header, `t` seconds into the hour.
    pub fn data(&self, t: f64) -> Vec<u8> {
        let degrees = |v: Option<f64>, per_degree: f64| v.map_or(NO_FIX, |v| (v * per_degree).round() as i32 as u32 & 0xFF_FFFF);
        let climb = (self.climb_ms.abs() * 8.0).round() as u32;
        let sign = if self.climb_ms < 0.0 && climb > 0 { 0x100 } else { 0 };
        let payload = pack(&[
            ((t * 4.0) as u32 % 60, 6),
            (self.state as u32, 2),
            (self.category as u32, 5),
            (self.emergency as u32, 3),
            (degrees(self.place.map(|p| p.0), 93206.0), 24),
            (degrees(self.place.map(|p| p.1), 46603.0), 24),
            (squeeze((self.speed_ms * 4.0).round() as u32, 6), 8),
            (squeeze((self.alt_m + 320.0).round() as u32, 12), 14),
            (squeeze(climb, 6) | sign, 9),
            ((self.track_deg / 360.0 * 512.0).round() as u32 % 512, 9),
            // the accuracy of an ordinary satellite receiver
            (0, 8),
            (6 | 3 << 3 | 3 << 5, 8),
        ]);
        [header(2, self.table, self.address), payload].concat()
    }
}

/// Data as a network packet of Issue 2: scrambled, or in the clear, with a CRC or with Reed–Solomon parity.
pub fn network_packet(data: &[u8], scrambled: bool, parity: bool) -> Vec<u8> {
    let head = 1 | if scrambled { 0 } else { 3 << 5 } | if parity { 0x80 } else { 0 };
    let mut b = vec![head];
    b.extend(if scrambled { on_words(data, xxtea_encrypt) } else { data.to_vec() });
    let check = if parity { ReedSolomon::new().parity(&b) } else { crc24(&b).to_be_bytes()[1..].to_vec() };
    [b, check].concat()
}

/// Where a packet goes out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Channel {
    /// 868.2 or 868.4 MHz.
    M(bool),
    Low,
    High,
}

impl Channel {
    fn link(self) -> &'static Link {
        match self {
            Channel::M(second) => &LINKS[second as usize],
            Channel::Low => &LINKS[2],
            Channel::High => &LINKS[3],
        }
    }

    /// A network packet's chips, with the usual preamble (8 times 01, 40 times 10, 12 times 10).
    fn chips(self, packet: &[u8]) -> Vec<u8> {
        let link = self.link();
        let preamble = match self {
            Channel::M(_) => [&[0, 1].repeat(3)[..], link.preamble].concat(),
            Channel::Low => [1, 0].repeat(40),
            Channel::High => link.preamble.to_vec(),
        };
        let frame = match self {
            Channel::Low => [&LOW_HEADER[..], packet, &[crc8(packet)]].concat(),
            _ => [&[packet.len() as u8], packet].concat(),
        };
        [preamble, chips(link, &link.sync.to_be_bytes()), chips(link, &frame)].concat()
    }

    /// A network packet on the air at `fs`, `offset_hz` from the centre, chips and carrier from a crystal `ppm` fast.
    pub fn modulate(self, packet: &[u8], fs: f64, offset_hz: f64, ppm: f64, amp: f32) -> Vec<Complex32> {
        modulate(self.link(), &self.chips(packet), fs, offset_hz, ppm, amp)
    }
}

fn modulate(link: &Link, chips: &[u8], fs: f64, offset_hz: f64, ppm: f64, amp: f32) -> Vec<Complex32> {
    let sps = fs / (link.baud * (1.0 + ppm * 1e-6));
    let level = |k: isize| if chips[k.clamp(0, chips.len() as isize - 1) as usize] == 1 { 1.0 } else { -1.0 };
    let offset = offset_hz + link.hz * ppm * 1e-6;
    let mut phase = 0f64;
    (0..(chips.len() as f64 * sps) as usize)
        .map(|i| {
            let k = (i as f64 / sps).floor();
            let v = tone(level(k as isize - 1), level(k as isize), level(k as isize + 1), i as f64 / sps - k, link.bt);
            phase = (phase + (offset + link.deviation * v) / fs).fract();
            Complex32::from_polar(amp, (2.0 * std::f64::consts::PI * phase) as f32)
        })
        .collect()
}

/// One of the demo's aircraft: made up, in circles around a point.
struct Demo {
    table: u8,
    address: u32,
    category: u8,
    /// The middle of its circle from the demo's place, km north and east, its radius in m, and how high.
    middle: (f64, f64),
    radius: f64,
    alt_m: f64,
    /// How far it goes up and down, m.
    swing: f64,
    speed_ms: f64,
    /// When in the second it sends, on which band, with what crystal and how strong.
    phase: f64,
    low: bool,
    ppm: f64,
    amp: f32,
}

const DEMO: [Demo; 4] = [
    // a paraglider in a thermal
    Demo {
        table: 8,
        address: 0xDE03FC,
        category: 7,
        middle: (4.0, 2.5),
        radius: 45.0,
        alt_m: 900.0,
        swing: 250.0,
        speed_ms: 10.5,
        phase: 0.23,
        low: false,
        ppm: 4.0,
        amp: 0.12,
    },
    // a glider going round its airfield
    Demo {
        table: 6,
        address: 0x000DE1,
        category: 4,
        middle: (-6.0, 5.0),
        radius: 2500.0,
        alt_m: 1300.0,
        swing: 150.0,
        speed_ms: 29.0,
        phase: 0.48,
        low: false,
        ppm: -6.0,
        amp: 0.16,
    },
    // a light aircraft
    Demo {
        table: 5,
        address: 0x000DE2,
        category: 1,
        middle: (2.0, -9.0),
        radius: 6000.0,
        alt_m: 700.0,
        swing: 40.0,
        speed_ms: 52.0,
        phase: 0.71,
        low: false,
        ppm: 9.0,
        amp: 0.2,
    },
    // a drone in privacy mode
    Demo {
        table: 0,
        address: 0x5EC2E7,
        category: 11,
        middle: (0.6, -0.4),
        radius: 120.0,
        alt_m: 190.0,
        swing: 15.0,
        speed_ms: 8.0,
        phase: 0.9,
        low: true,
        ppm: -3.0,
        amp: 0.2,
    },
];

impl Demo {
    fn at(&self, t: f64, lat: f64, lon: f64) -> Flight {
        let turn = self.speed_ms * t / self.radius;
        // up and down once in ten minutes
        let slow = 2.0 * std::f64::consts::PI / 600.0;
        let north = self.middle.0 * 1e3 + self.radius * turn.cos();
        let east = self.middle.1 * 1e3 + self.radius * turn.sin();
        Flight {
            table: self.table,
            address: self.address,
            category: self.category,
            state: 2,
            emergency: 1,
            place: Some((lat + north / 111_320.0, lon + east / (111_320.0 * lat.to_radians().cos()))),
            alt_m: self.alt_m + self.swing * (slow * t).sin(),
            speed_ms: self.speed_ms,
            climb_ms: self.swing * slow * (slow * t).cos(),
            track_deg: (turn.to_degrees() + 90.0).rem_euclid(360.0),
        }
    }
}

/// Adds made-up aircraft around `lat`, `lon` to a capture, `t0` seconds into the demo: a packet a second from each,
/// on the M-band's two channels in turns or on the O-band.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64, lat: f64, lon: f64) {
    for d in &DEMO {
        // one that the start of the capture cuts goes on in it
        let mut k = (t0 - d.phase - 0.01).ceil().max(0.0) as u64;
        while k as f64 + d.phase < t0 + x.len() as f64 / fs {
            let t = k as f64 + d.phase;
            let channel = if d.low { Channel::Low } else { Channel::M(k % 2 == 1) };
            k += 1;
            let offset = channel.link().hz - center_hz;
            if offset.abs() + HALF > fs / 2.0 {
                continue;
            }
            let packet = network_packet(&d.at(t, lat, lon).data(t), true, false);
            let at = ((t - t0) * fs).round() as isize;
            let packet = channel.modulate(&packet, fs, offset, d.ppm, d.amp);
            for (o, v) in x.iter_mut().skip(at.max(0) as usize).zip(packet.iter().skip((-at).max(0) as usize)) {
                *o += *v;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lora, wmbus, zwave};

    struct Noise(u64);

    impl Noise {
        fn uniform(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 11) as f64 / (1u64 << 53) as f64).max(1e-12)
        }

        fn add(&mut self, x: &mut [Complex32], sigma: f64) {
            for v in x {
                let (r, p) = ((-2.0 * self.uniform().ln()).sqrt() * sigma, 2.0 * std::f64::consts::PI * self.uniform());
                *v += Complex32::new((r * p.cos()) as f32, (r * p.sin()) as f32);
            }
        }
    }

    /// Noise per component for `snr_db` in 100 kHz under a signal of amplitude `amp`.
    fn sigma(amp: f64, fs: f64, snr_db: f64) -> f64 {
        (amp * amp * fs / NOISE_HZ / 10f64.powf(snr_db / 10.0) / 2.0).sqrt()
    }

    fn put(x: &mut [Complex32], at: usize, packet: &[Complex32]) {
        for (o, v) in x[at..].iter_mut().zip(packet) {
            *o += *v;
        }
    }

    fn flight() -> Flight {
        Flight {
            table: 5,
            address: 0x00_0ABC,
            category: 4,
            state: 2,
            emergency: 1,
            place: Some((-12.345, 98.765)),
            alt_m: 1000.0,
            speed_ms: 30.0,
            climb_ms: -2.5,
            track_deg: 270.0,
        }
    }

    const ALL: [Channel; 4] = [Channel::M(false), Channel::M(true), Channel::Low, Channel::High];

    /// `n` packets 25 ms apart over noise.
    #[allow(clippy::too_many_arguments)]
    fn capture(ch: Channel, packet: &[u8], n: usize, fs: f64, center: f64, ppm: f64, snr_db: f64, seed: u64) -> Vec<Complex32> {
        let mut x = vec![Complex32::default(); (fs * 0.025 * (n as f64 + 1.0)) as usize];
        let one = ch.modulate(packet, fs, ch.link().hz - center, ppm, 0.3);
        for k in 0..n {
            put(&mut x, (fs * 0.025 * (k as f64 + 0.5)) as usize + k, &one);
        }
        Noise(seed).add(&mut x, sigma(0.3, fs, snr_db));
        x
    }

    fn scan_all(x: &[Complex32], fs: f64, center: f64) -> Vec<Packet> {
        all_packets(x.len(), fs, center, |at, out| out.copy_from_slice(&x[at..at + out.len()]))
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn xxtea_matches_published_vectors() {
        // the ones that implementations of XXTEA pass around (here from the crate xxtea-nostd), at the cipher's own
        // number of rounds
        for (key, plain, cipher) in [
            ("00000000000000000000000000000000", "0000000000000000", "ab043705808c5d57"),
            ("0102040810204080fffefcf8f0e0c080", "0000000000000000", "d1e78be2c746728a"),
            ("9e3779b99b9773e9b979379e6b695156", "ffffffffffffffff", "67ed0ea8e8973fc5"),
            ("0102040810204080fffefcf8f0e0c080", "fffefcf8f0e0c080", "8c3707c01c7fccc4"),
            ("ffffffffffffffffffffffffffffffff", "157c13a850ba5e57306d7791", "b2601cefb078b772abccba6a"),
        ] {
            let words = |s: &str| -> Vec<u32> { unhex(s).chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect() };
            let key: [u32; 4] = words(key).try_into().unwrap();
            let mut v = words(plain);
            let rounds = 6 + 52 / v.len() as u32;
            xxtea_encrypt(&mut v, &key, rounds);
            assert_eq!(v, words(cipher));
            xxtea_decrypt(&mut v, &key, rounds);
            assert_eq!(v, words(plain));
        }
        // five words of six rounds, as a traffic payload has them
        let data = flight().data(0.0);
        assert_eq!((data.len(), on_words(&on_words(&data, xxtea_encrypt), xxtea_decrypt)), (20, data));
    }

    #[test]
    fn check_values() {
        // B.3, example 2; its last octet is printed as 0x55, but its bits as 11010101
        assert_eq!(pack(&[(0x12AA, 14), (0x355, 10)]), [0xAA, 0x52, 0xD5]);
        assert_eq!((field(&[0xAA, 0x52, 0xD5], 0, 14), field(&[0xAA, 0x52, 0xD5], 14, 10)), (0x12AA, 0x355));
        // the examples of G.1.7 to G.1.9: altitude + 320 m, speed in quarters, climb in eighths
        let altitudes = [(320, 12, 0x0140), (1320, 12, 0x0528), (61_424, 12, 0x3FFE)];
        let others = [(3, 6, 3), (480, 6, 0xC4), (944, 6, 0xFE), (80, 6, 0x48), (952, 6, 0xFF)];
        for (v, n, code) in altitudes.into_iter().chain(others) {
            assert_eq!((squeeze(v, n), expand(code, n)), (code, v), "{v}");
        }
        assert!((0..4000).all(|v| (expand(squeeze(v, 12), 12) as i32 - v as i32).abs() < 1));
        // CRC-8 with the polynomial 0x07 gives 0xF4 over "123456789" from zero; the start 0x71 is as good as an
        // octet changed by it
        assert_eq!(crc8(b"\x4023456789"), 0xF4);
        // the specification's own way to the CRC-24 (E.3.1) and Mode S's here
        let pass = |r: u32, b: u8| (0..8).fold(r | b as u32, |r, _| (if r >> 31 == 1 { r ^ 0xFFFA_0480 } else { r }) << 1);
        let data = flight().data(3.0);
        assert_eq!(data.iter().chain(&[0; 3]).fold(0, |r, &b| pass(r, b)) >> 8, crc24(&data));
        // ogn-tracker looks for F5 72 4B in Manchester code: the end of the preamble reads as an octet too
        let m = Receiver::new(&LINKS[0], 400e3);
        assert_eq!(m.lead[2..], chips(&LINKS[0], &[0xF5, 0x72, 0x4B]));
        assert_eq!(chips(&LINKS[0], &[0x01]), [1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 0, 1]);
        assert!(in_range(868e6, 869e6) && in_range(869.525e6, 869.525e6) && !in_range(868.5e6, 869.4e6) && !in_range(902e6, 928e6));
    }

    #[test]
    fn reed_solomon() {
        let code = ReedSolomon::new();
        // a primitive polynomial and element: every power another number
        let mut seen = code.exp;
        seen.sort();
        assert!(seen.iter().enumerate().all(|(i, &v)| v as usize == i + 1));
        // the field itself, by the book: carry-less multiplication modulo x⁸ + x⁴ + x³ + x² + 1
        let slow = |a: u8, b: u8| {
            (0..8).rev().fold(0u16, |r, i| {
                let r = if r & 0x80 != 0 { r << 1 ^ 0x11D } else { r << 1 };
                r ^ if b >> i & 1 == 1 { a as u16 } else { 0 }
            }) as u8
        };
        assert!((0..=255u8).all(|a| [1, 2, 3, 29, 142, 255].iter().all(|&b| code.mul(a, b) == slow(a, b))));
        let mut rng = Noise(3);
        for len in [41, 100, 223] {
            let data: Vec<u8> = (0..len).map(|_| (rng.uniform() * 256.0) as u8).collect();
            let word = [&data[..], &code.parity(&data)].concat();
            // the roots are α^(11·121) and so on
            let power = |n: usize| (0..n % 255).fold(1, |v, _| slow(v, 2));
            assert!((121..153).all(|i| word.iter().fold(0, |r, &b| slow(r, power(11 * i)) ^ b) == 0));
            for errors in [0, 1, 7, 16, 17, 30] {
                let mut bad = word.clone();
                for k in 0..errors {
                    bad[k * (word.len() / 31) + k % 2] ^= 1 + (rng.uniform() * 255.0) as u8;
                }
                assert_eq!(code.correct(&mut bad), errors <= 16, "{len} {errors}");
                assert_eq!(bad == word, errors <= 16);
            }
        }
    }

    #[test]
    fn every_channel_with_poor_crystals() {
        let packet = network_packet(&flight().data(10.0), true, false);
        for channel in ALL {
            for (fs, ppm) in [(1.024e6, 10.0), (2e6, 20.0), (2.28e6, -20.0), (2.4e6, 45.0), (4.56e6, -45.0), (20e6, 30.0)] {
                let center = channel.link().hz - 0.23 * fs;
                let x = capture(channel, &packet, 3, fs, center, ppm, 14.0, 3);
                let r = scan(&x, fs, center).unwrap_or_else(|| panic!("{channel:?} {fs} {ppm}"));
                assert_eq!((r.packets, r.other, r.aircraft.len()), (3, 0, 1), "{channel:?} {fs} {ppm}");
                let a = &r.aircraft[0];
                assert_eq!((&a.address[..], a.address_kind, a.category, a.airborne, a.emergency), ("000ABC", "icao", Some("glider"), Some(true), false));
                assert!((a.lat.unwrap() + 12.345).abs() < 1e-5 && (a.lon.unwrap() - 98.765).abs() < 2e-5);
                assert_eq!((a.alt_m, a.speed_ms, a.climb_ms, a.track_deg), (Some(1000.0), Some(30.0), Some(-2.5), Some(270.0)));
                assert!((a.freq_hz - channel.link().hz * (1.0 + ppm * 1e-6)).abs() < 200.0, "{channel:?} {fs}: {}", a.freq_hz);
                assert!((a.snr_db - 14.0).abs() < 1.5, "{channel:?} {fs}: {}", a.snr_db);
                // the preamble comes before the sync word: 24 chips, 80, 24
                let lead = if channel == Channel::Low { 80.0 } else { 24.0 } / channel.link().baud;
                assert!((a.first_s - 0.0125 - lead).abs() < 5e-6, "{channel:?} {}", a.first_s);
                assert!((a.last_s - a.first_s - 0.05).abs() < 5e-6, "{channel:?} {}", a.last_s);
            }
        }
    }

    #[test]
    fn a_strong_one_is_heard_once() {
        // 50 dB: what a clean signal leaves on the next channel is far above the noise there
        let packet = network_packet(&flight().data(10.0), true, false);
        for (fs, center) in [(2.4e6, 868.9e6), (20e6, 866.0e6)] {
            for channel in ALL {
                let r = scan(&capture(channel, &packet, 4, fs, center, -9.0, 50.0, 8), fs, center).unwrap();
                assert_eq!((r.packets, r.other), (4, 0), "{channel:?} {fs}");
                assert!((r.aircraft[0].freq_hz - channel.link().hz * (1.0 - 9e-6)).abs() < 200.0);
            }
        }
    }

    #[test]
    fn what_an_aircraft_may_leave_out() {
        let read = |f: &Flight| presentation(1, Some(&f.data(0.0))).aircraft.unwrap();
        let a = read(&Flight { place: None, category: 0, state: 0, emergency: 2, speed_ms: 0.0, ..flight() });
        assert_eq!((a.lat, a.lon, a.category, a.airborne, a.emergency), (None, None, None, None, true));
        assert_eq!((a.speed_ms, a.track_deg), (Some(0.0), None));
        let mut d = flight().data(0.0);
        // speed, altitude and climb with every bit set
        d[13..17].copy_from_slice(&[0xFF; 4]);
        let a = presentation(0, Some(&d)).aircraft.unwrap();
        assert_eq!((a.speed_ms, a.alt_m, a.climb_ms, a.track_deg), (None, None, None, None));
        // a version not written yet may have anything in the same places
        assert!(presentation(2, Some(&flight().data(0.0))).aircraft.is_none());
        let kind = |category: u8| read(&Flight { category, ..flight() }).category.unwrap();
        assert_eq!([1, 2, 3, 4, 5, 6].map(kind), ["light", "heavy", "helicopter", "glider", "balloon", "light"]);
        assert_eq!([7, 8, 9, 10, 11, 12].map(kind), ["paraglider", "parachutist", "other", "light", "drone", "drone"]);
        assert_eq!([13, 14, 15, 16, 17, 20].map(kind), ["drone", "drone", "helicopter", "hang_glider", "paraglider", "other"]);
    }

    #[test]
    fn privacy_mode_gives_no_address() {
        let (fs, center) = (2e6, 868.6e6);
        let mut x = vec![Complex32::default(); (fs * 0.2) as usize];
        // two of them, and one with an address
        for (k, (table, address)) in [(0, 0x123456), (0, 0x654321), (0, 0x123456), (7, 0x123456)].into_iter().enumerate() {
            let packet = network_packet(&Flight { table, address, ..flight() }.data(0.0), true, false);
            let one = Channel::M(k % 2 == 1).modulate(&packet, fs, LINKS[k % 2].hz - center, 0.0, 0.3);
            put(&mut x, (fs * (0.02 + 0.04 * k as f64)) as usize, &one);
        }
        Noise(5).add(&mut x, sigma(0.3, fs, 15.0));
        let r = scan(&x, fs, center).unwrap();
        let got: Vec<_> = r.aircraft.iter().map(|a| (&a.address[..], a.address_kind, a.packets)).collect();
        assert_eq!(got, [("", "random", 2), ("", "random", 1), ("123456", "ogn", 1)]);
        assert!(!serde_json::to_string(&r).unwrap().contains("654321"));
    }

    #[test]
    fn other_payloads_give_their_kind_only() {
        let (fs, center) = (2e6, 869.2e6);
        let status = [header(3, 6, 0x11), vec![0x5A; 7]].concat();
        // two aircraft in a rebroadcast, 38 octets and what makes the length a multiple of four
        let uplink = [header(4, 9, 0x22), vec![0x77; 39]].concat();
        let weather = [header(5, 9, 0x22), (0..183u8).collect()].concat();
        let list = [
            (Channel::M(true), &status, true, false, "status"),
            (Channel::High, &status, false, false, "status"),
            (Channel::High, &uplink, true, true, "traffic_uplink"),
            (Channel::High, &weather, true, true, "fisb_uplink"),
            (Channel::M(true), &uplink, true, true, "traffic_uplink"),
            (Channel::M(true), &flight().data(0.0), false, true, "traffic"),
        ];
        let mut x = vec![Complex32::default(); (fs * 0.3) as usize];
        for (k, (channel, data, scrambled, parity, _)) in list.into_iter().enumerate() {
            let one = channel.modulate(&network_packet(data, scrambled, parity), fs, channel.link().hz - center, 7.0, 0.3);
            put(&mut x, (fs * (0.02 + 0.045 * k as f64)) as usize, &one);
        }
        Noise(9).add(&mut x, sigma(0.3, fs, 16.0));
        let got = scan_all(&x, fs, center);
        assert_eq!(got.iter().map(|p| p.kind).collect::<Vec<_>>(), list.map(|l| l.4));
        let r = report(got, 0.3).unwrap();
        assert_eq!((r.aircraft.len(), r.packets, r.other), (1, 6, 0));
        // a key nobody published, over good octets
        let mut b = network_packet(&flight().data(0.0), true, false);
        b.truncate(21);
        b[0] |= 1 << 5;
        b.extend(&crc24(&b).to_be_bytes()[1..]);
        let (version, data) = network(&b, &ReedSolomon::new()).unwrap();
        assert_eq!((presentation(version, data.as_deref()).kind, data), ("other", None));
    }

    #[test]
    fn parity_repairs_a_burst() {
        let (fs, center) = (4e6, 869.2e6);
        let data = [header(5, 9, 0x22), (0..119u8).collect()].concat();
        let mut one = Channel::High.modulate(&network_packet(&data, true, true), fs, LINKS[3].hz - center, 0.0, 0.3);
        // 0.4 ms of something else on top: ten octets
        let hit = one.len() / 2;
        for (i, v) in one[hit..hit + 1600].iter_mut().enumerate() {
            *v += Complex32::from_polar(1.0, 0.31 * i as f32);
        }
        let mut x = vec![Complex32::default(); (fs * 0.05) as usize];
        put(&mut x, 40_000, &one);
        Noise(2).add(&mut x, sigma(0.3, fs, 18.0));
        assert_eq!(scan_all(&x, fs, center).iter().map(|p| p.kind).collect::<Vec<_>>(), ["fisb_uplink"]);
    }

    /// A frame with FLARM's sync word, whose contents are made up.
    fn other_sync(fs: f64, offset: f64) -> Vec<Complex32> {
        let link = &LINKS[0];
        let octets = [&[0x31, 0xFA, 0xB6][..], &[0x9C; 26]].concat();
        let c = [&[0, 1, 0, 1][..], link.preamble, &chips(link, &octets)].concat();
        modulate(link, &c, fs, offset, 5.0, 0.3)
    }

    #[test]
    fn other_systems_are_counted_and_no_more() {
        let (fs, center) = (2.4e6, 868.9e6);
        let mut x = vec![Complex32::default(); (fs * 0.4) as usize];
        for k in 0..4 {
            put(&mut x, (fs * (0.02 + 0.03 * k as f64)) as usize, &other_sync(fs, LINKS[k % 2].hz - center));
        }
        // PilotAware's frame around octets of its own
        for k in 0..3 {
            let one = Channel::Low.modulate(&[0x24; 24], fs, LINKS[2].hz - center, -8.0, 0.3);
            put(&mut x, (fs * (0.2 + 0.05 * k as f64)) as usize, &one);
        }
        Noise(4).add(&mut x, sigma(0.3, fs, 15.0));
        let r = scan(&x, fs, center).unwrap();
        assert_eq!((r.packets, r.times.len(), r.other, r.aircraft.len()), (0, 0, 7, 0));
    }

    #[test]
    fn a_broken_packet_is_nothing() {
        let (fs, center) = (2e6, 869.0e6);
        for channel in ALL {
            let good = network_packet(&flight().data(0.0), true, false);
            let mut wrong = good.clone();
            wrong[9] ^= 4;
            let whole = channel.modulate(&good, fs, channel.link().hz - center, 0.0, 0.3);
            // its checksum wrong, its end missing, its beginning missing, and one that runs into the end of the capture
            let bad = channel.modulate(&wrong, fs, channel.link().hz - center, 0.0, 0.3);
            let mut x = vec![Complex32::default(); (fs * 0.12) as usize];
            put(&mut x, 20_000, &whole[..whole.len() * 9 / 10]);
            put(&mut x, 80_000, &whole[whole.len() * 3 / 10..]);
            if channel != Channel::Low {
                put(&mut x, 140_000, &bad);
            }
            let last = x.len() - whole.len() / 2;
            put(&mut x, last, &whole);
            Noise(6).add(&mut x, sigma(0.3, fs, 20.0));
            assert!(scan(&x, fs, center).is_none(), "{channel:?}");
        }
        assert!(scan(&[], 2e6, 868.3e6).is_none() && scan(&vec![Complex32::default(); 100_000], 2e6, 868.3e6).is_none());
    }

    #[test]
    fn neighbours_are_nothing() {
        let (fs, center) = (2.4e6, 868.9e6);
        let mut x = vec![Complex32::default(); (2.0 * fs) as usize];
        // bursts of noise too, which open the gate
        Noise(11).add(&mut x, 0.1);
        for k in 0..20 {
            for v in &mut x[k * 240_000..][..60_000] {
                *v *= 4.0;
            }
        }
        assert!(scan_all(&x, fs, center).is_empty());

        // meters, Z-Wave and LoRa, each on ADS-L's own channels, where some of them do go
        let mut x = vec![Complex32::default(); (3.0 * fs) as usize];
        let meter = wmbus::chips_t(&wmbus::DEMO.frame_a(&[0x7A; 60]));
        for k in 0..100 {
            let hz = [868.2e6, 868.4e6, 869.525e6][k % 3] - center + 700.0 * (k as f64 - 50.0);
            put(&mut x, 10_000 + 70_000 * k, &wmbus::modulate(&meter, fs, hz, 1.0 + 1e-3 * (k % 7) as f64, 0.2));
            let rate = [&zwave::R1, &zwave::R2, &zwave::R3][k / 3 % 3];
            let f = zwave::frame(rate, 0xC0DE_5A71, 1, 9, zwave::Kind::Single, k as u8, &[0x5A; 20]);
            put(&mut x, 45_000 + 70_000 * k, &zwave::modulate(rate, 40, &f, fs, hz, 10.0, 0.2));
        }
        let payload: Vec<u8> = (0..40u8).map(|i| i.wrapping_mul(91)).collect();
        for (k, (hz, sf, bw)) in [(868.1e6, 7, 125e3), (868.2e6, 7, 250e3), (868.4e6, 8, 125e3), (869.525e6, 9, 250e3)].into_iter().enumerate() {
            let tx = lora::Tx { sf, bw, cr: 1, sync_word: 0x12, preamble: 16, crc: true, inverted: false };
            for i in 0..8 {
                tx.add_to(&mut x, fs, 0.02 + 0.35 * i as f64 + 0.07 * k as f64, &payload, hz - center, hz, 10.0, 0.2);
            }
        }
        Noise(12).add(&mut x, 0.03);
        assert!(scan_all(&x, fs, center).is_empty());

        // and the other way round
        let packet = network_packet(&flight().data(0.0), true, false);
        let mut x = vec![Complex32::default(); (fs * 0.5) as usize];
        for k in 0..12 {
            let channel = ALL[k % 4];
            put(&mut x, (fs * (0.01 + 0.04 * k as f64)) as usize, &channel.modulate(&packet, fs, channel.link().hz - center, 5.0, 0.3));
        }
        Noise(13).add(&mut x, 0.02);
        assert_eq!(scan_all(&x, fs, center).len(), 12);
        assert!(zwave::scan(&x, fs, center).is_none() && wmbus::report(&x, fs, center).is_none());
        assert!(lora::scan(&x, fs, -1.0e6, 1.0e6).iter().all(|p| !p.header));
    }

    #[test]
    fn the_demo_flies() {
        let (fs, center, t0) = (2.4e6, 868.9e6, 100.0);
        let mut x = vec![Complex32::default(); (fs * 4.0) as usize];
        // in two pieces that meet in the middle of a packet
        let (a, b) = x.split_at_mut((fs * 2.232) as usize);
        add_demo(a, fs, center, t0, 10.0, 20.0);
        add_demo(b, fs, center, t0 + 2.232, 10.0, 20.0);
        Noise(2).add(&mut x, 0.02);
        let cs8: Vec<u8> = x.iter().flat_map(|v| [v.re, v.im]).map(|v| (v * 128.0).round() as i8 as u8).collect();
        let r = scan_cs8(&cs8, fs, center).unwrap();
        let got: Vec<_> = r.aircraft.iter().map(|a| (a.address_kind, a.category.unwrap(), a.packets)).collect();
        assert_eq!(got, [("fanet", "paraglider", 4), ("flarm", "glider", 4), ("icao", "light", 4), ("random", "drone", 4)]);
        assert_eq!((r.packets, r.times.len(), r.other, r.seconds), (16, 16, 0, 4.0));
        assert!(r.times.windows(2).all(|w| w[0] < w[1]) && r.times[15] < 4.0);
        assert!(r.aircraft.iter().all(|a| (a.lat.unwrap() - 10.0).abs() < 0.15 && (a.lon.unwrap() - 20.0).abs() < 0.15));
        assert!(r.aircraft.iter().all(|a| a.alt_m.unwrap() > 100.0));
    }

    /// Packets read against SNR in 100 kHz (`cargo test --release adsl -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn sensitivity() {
        let (fs, n) = (2e6, 100);
        let packet = network_packet(&flight().data(0.0), true, false);
        for snr in [14.0, 12.0, 11.0, 10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0, 0.0] {
            let count = |channel: Channel, center: f64| {
                let all = scan_all(&capture(channel, &packet, n, fs, center, 14.0, snr, 7), fs, center);
                all.iter().filter(|p| p.kind == "traffic").count()
            };
            eprintln!("{snr:>4} dB of {n}: M {}, low {}, high {}", count(ALL[0], 867.9e6), count(ALL[2], 869.0e6), count(ALL[3], 869.0e6));
        }
    }

    /// Seconds of CPU for 6 s of signal: a quiet band, the demo, and one LoRa packet after another.
    #[test]
    #[ignore]
    fn speed() {
        for fs in [2e6, 2.4e6, 4e6, 20e6] {
            let center = 868.9e6;
            let mut x = vec![Complex32::default(); (fs * 6.0) as usize];
            Noise(3).add(&mut x, 0.03);
            let to_cs8 = |x: &[Complex32]| -> Vec<u8> {
                x.iter().flat_map(|v| [v.re, v.im]).map(|v| (v * 128.0).round().clamp(-127.0, 127.0) as i8 as u8).collect()
            };
            let quiet = to_cs8(&x);
            add_demo(&mut x, fs, center, 0.0, 10.0, 20.0);
            let demo = to_cs8(&x);
            for hz in [868.3e6, 869.525e6] {
                let tx = lora::Tx { sf: 11, bw: 250e3, cr: 1, sync_word: 0x2B, preamble: 16, crc: true, inverted: false };
                for i in 0..6 {
                    tx.add_to(&mut x, fs, i as f64, &[0x5A; 60], hz - center, hz, 10.0, 0.2);
                }
            }
            let busy = to_cs8(&x);
            for (name, cs8) in [("quiet", quiet), ("demo", demo), ("busy", busy)] {
                let t = std::time::Instant::now();
                let r = scan_cs8(&cs8, fs, center);
                eprintln!("{:.2} MS/s {name}: {:.4} s a second, {:?}", fs / 1e6, t.elapsed().as_secs_f64() / 6.0, r.map(|r| (r.packets, r.other)));
            }
        }
    }
}
