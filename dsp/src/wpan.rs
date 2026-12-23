//! Zigbee and Thread: IEEE 802.15.4 in the 2.4 GHz band (IEEE 802.15.4-2015, clause 12: O-QPSK with half-sine chips
//! at 2 Mchip/s, 32 chips for each 4 bits; channels 11–26 every 5 MHz from 2405 MHz).
//!
//! The preamble is one symbol eight times over, so the signal repeats every 16 µs for 128 µs: that shows in the
//! autocorrelation whatever the frequency error, and its phase gives most of that error. The rest is a choice
//! between multiples of 62.5 kHz, settled together with the timing by the symbol's own waveform. Every later symbol
//! goes to the best of sixteen waveforms, and the frame check sequence (CRC-16) decides whether the frame counts.
//!
//! The card's constellation is the chips': each pair, I where its half-sine peaks and Q a chip later where its own
//! does, on the phase of the symbol they belong to. Those are QPSK's four points, and where the standard measures a
//! transmitter's error vector too.
//!
//! Only the MAC header is read, which goes out in the clear, and a beacon's description of its network. What the
//! devices tell each other is encrypted in both systems and is not looked at. The network layer's first octets tell
//! Zigbee (Zigbee specification 05-3474, 3.3.1) from Thread (6LoWPAN, RFC 6282, under the MAC's own encryption).

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::Constellation;
use crate::filter::{ComplexDecimator, lowpass, resample_poly};
use crate::fm::Mixer;

/// Decoding rate and samples in a 16 µs symbol at it.
const FS: f64 = 4e6;
const SYM: usize = 64;
/// Preamble symbols the search looks at together.
const PRE: usize = 4;
/// How alike the signal has to be to itself 16 µs later: a preamble as strong as the noise reaches 0.5, noise by
/// itself 0.06 ± 0.03.
const REPEATS: f32 = 0.36;
/// The share of the averaged preamble that must be the symbol's waveform. Other periodic signals stay under 0.3.
const LIKE: f32 = 0.55;

pub const CHANNELS: std::ops::RangeInclusive<u8> = 11..=26;

pub fn channel_hz(ch: u8) -> f64 {
    2405e6 + 5e6 * (ch as f64 - 11.0)
}

/// The chips of a symbol (table 12-1): seven rotations of the first by four chips, then the same eight with every
/// other chip inverted.
fn chips(sym: u8) -> [u8; 32] {
    const FIRST: u32 = 0b1101_1001_1100_0011_0101_0010_0010_1110;
    let rot = FIRST.rotate_right(4 * (sym as u32 & 7));
    std::array::from_fn(|i| ((rot >> (31 - i)) as u8 & 1) ^ (sym >> 3 & i as u8 & 1))
}

/// O-QPSK: even chips on I, odd ones on Q half a pulse later, each a half-sine two chips long. `t` in chips.
fn wave(chips: &[u8], t: f64) -> Complex32 {
    let branch = |t: f64, odd: usize| {
        if t < 0.0 {
            return 0.0;
        }
        let k = (t / 2.0) as usize;
        let level = chips.get(2 * k + odd).map_or(0.0, |&c| 2.0 * c as f64 - 1.0);
        (level * (std::f64::consts::PI * (t - 2.0 * k as f64) / 2.0).sin()) as f32
    };
    Complex32::new(branch(t, 0), branch(t - 1.0, 1))
}

/// The sixteen waveforms, a symbol each.
fn references() -> Vec<[Complex32; SYM]> {
    (0..16).map(|s| {
        let c = chips(s);
        std::array::from_fn(|n| wave(&c, n as f64 * 32.0 / SYM as f64))
    }).collect()
}

/// The frame check sequence: ITU-T CRC-16, least significant bit first, from zero.
pub fn fcs(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |mut r, &b| {
        r ^= b as u16;
        for _ in 0..8 {
            r = if r & 1 == 1 { r >> 1 ^ 0x8408 } else { r >> 1 };
        }
        r
    })
}

// ---------- the receiver ----------

/// A frame whose check sequence held.
#[derive(Clone, Debug)]
pub struct Packet {
    pub t: f64,
    pub channel: u8,
    pub offset_hz: f64,
    pub snr_db: f32,
    /// Without the check sequence.
    pub bytes: Vec<u8>,
    /// Its chips as QPSK points, a pair of them each.
    pub chips: Vec<Complex32>,
}

fn at(x: &[Complex32], t: f64) -> Complex32 {
    let k = t.floor();
    let a = (t - k) as f32;
    let k = k as usize;
    match (x.get(k), x.get(k + 1)) {
        (Some(p), Some(q)) => p * (1.0 - a) + q * a,
        _ => Complex32::default(),
    }
}

/// Where the repetition over 16 µs is clear: (first sample of the best stretch, phase over one period).
fn preambles(x: &[Complex32]) -> Vec<(usize, f32)> {
    let win = (PRE - 1) * SYM;
    if x.len() < win + SYM + 1 {
        return Vec::new();
    }
    let (mut c, mut p, mut q) = (rustfft::num_complex::Complex64::default(), 0f64, 0f64);
    let wide = |v: Complex32| rustfft::num_complex::Complex64::new(v.re as f64, v.im as f64);
    let mut out: Vec<(usize, f32)> = Vec::new();
    // the best of a run of samples over the threshold
    let mut run: Option<(usize, usize, f32, f32)> = None;
    for n in 0..x.len() - SYM {
        c += wide(x[n + SYM]) * wide(x[n]).conj();
        p += x[n].norm_sqr() as f64;
        q += x[n + SYM].norm_sqr() as f64;
        if n >= win {
            let m = n - win;
            c -= wide(x[m + SYM]) * wide(x[m]).conj();
            p -= x[m].norm_sqr() as f64;
            q -= x[m + SYM].norm_sqr() as f64;
        }
        if n + 1 < win {
            continue;
        }
        let rho = (c.norm() / (p * q).max(1e-30).sqrt()) as f32;
        let start = n + 1 - win;
        if rho > REPEATS {
            match &mut run {
                Some((last, best, top, phase)) => {
                    *last = start;
                    if rho > *top {
                        (*best, *top, *phase) = (start, rho, c.arg() as f32);
                    }
                }
                None => run = Some((start, start, rho, c.arg() as f32)),
            }
        } else if let Some((last, best, _, phase)) = run {
            if start > last + SYM / 2 {
                out.push((best, phase));
                run = None;
            }
        }
    }
    out.extend(run.map(|(_, best, _, phase)| (best, phase)));
    out
}

/// Symbol timing (a sample at or after `n0` where a symbol starts) and the frequency, cycles per sample, of the
/// preamble at `n0` whose phase turns by `phase` in a symbol.
fn lock(x: &[Complex32], n0: usize, phase: f32, zero: &[Complex32; SYM]) -> Option<(f64, f64)> {
    if n0 + PRE * SYM > x.len() {
        return None;
    }
    let mean: Vec<Complex32> = (0..SYM)
        .map(|n| (0..PRE).map(|m| x[n0 + n + m * SYM] * Complex32::from_polar(1.0, -phase * m as f32)).sum())
        .collect();
    let energy: f32 = mean.iter().map(|v| v.norm_sqr()).sum::<f32>() * zero.iter().map(|v| v.norm_sqr()).sum::<f32>();
    let turn = 2.0 * std::f32::consts::PI;
    // both ends' crystals: ±40 ppm for the devices, ±20 for a cheap receiver
    let mut best = (0f32, 0usize, 0f64, [0f32; SYM]);
    for k in -3..=3 {
        let f = (phase / turn + k as f32) / SYM as f32;
        let y: Vec<Complex32> = mean.iter().enumerate().map(|(n, v)| v * Complex32::from_polar(1.0, -turn * f * n as f32)).collect();
        let fit: [f32; SYM] = std::array::from_fn(|d| (0..SYM).map(|n| y[(n + d) % SYM] * zero[n].conj()).sum::<Complex32>().norm_sqr() / energy);
        let d = (0..SYM).max_by(|&a, &b| fit[a].total_cmp(&fit[b]))?;
        if fit[d] > best.0 {
            best = (fit[d], d, f as f64, fit);
        }
    }
    let (top, d, f, fit) = best;
    if top < LIKE {
        return None;
    }
    let (a, b) = (fit[(d + SYM - 1) % SYM], fit[(d + 1) % SYM]);
    let frac = 0.5 * (a - b) / (a - 2.0 * top + b).min(-1e-9);
    Some((n0 as f64 + d as f64 + frac as f64, f))
}

fn filter(dec: usize, fs: f64) -> Vec<f32> {
    lowpass(if dec > 1 { 12 * dec + 1 } else { 25 }, 1.25e6, fs)
}

/// One channel of a capture at the decoding rate.
fn channel(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Complex32> {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let (x, fs) = if (fs / FS).fract().abs() > 1e-9 { (resample_poly(&x, 4000, (fs / 1e3).round() as usize), FS) } else { (x, fs) };
    let dec = (fs / FS).round() as usize;
    let mut y = Vec::with_capacity(x.len() / dec + 1);
    ComplexDecimator::new(filter(dec, fs), dec).process(&x, &mut y);
    y
}

/// All four channels a 20 MS/s capture holds at once. They sit a quarter of the rate apart, so one filter serves
/// them all: its taps in four groups, put together with a different turn for each channel.
fn bank(iq: &[Complex32], fs: f64, first: f64) -> [Vec<Complex32>; 4] {
    let dec = (fs / FS).round() as usize;
    let h = filter(dec, fs);
    let mut x = iq.to_vec();
    Mixer::new(first, fs).process(&mut x);
    let mut out: [Vec<Complex32>; 4] = std::array::from_fn(|_| Vec::with_capacity(x.len() / dec + 1));
    for (i, w) in x.windows(h.len()).step_by(dec).enumerate() {
        let mut part = [Complex32::default(); 4];
        for (v, c) in w.chunks_exact(4).zip(h.chunks_exact(4)) {
            for m in 0..4 {
                part[m] += v[m] * c[m];
            }
        }
        part[0] += w[h.len() - 1] * h[h.len() - 1];
        let first = i * dec;
        for (j, y) in out.iter_mut().enumerate() {
            let turn = |m: usize| [Complex32::new(1.0, 0.0), Complex32::new(0.0, -1.0), Complex32::new(-1.0, 0.0), Complex32::new(0.0, 1.0)][j * (first + m) % 4];
            y.push((0..4).map(|m| part[m] * turn(m)).sum());
        }
    }
    out
}

/// Frames in one channel's samples; `off`: the channel from the capture's centre.
fn frames(y: &[Complex32], channel: u8, off: f64, refs: &[[Complex32; SYM]]) -> Vec<Packet> {
    let mut out = Vec::new();
    let mut busy = 0f64;
    for (n0, phase) in preambles(y) {
        if (n0 as f64) < busy {
            continue;
        }
        let Some((t, f)) = lock(y, n0, phase, &refs[0]) else { continue };
        if let Some((mut p, end)) = frame(y, t, f, channel, refs) {
            p.offset_hz += off;
            busy = end;
            out.push(p);
        }
    }
    out
}

/// The frame whose preamble has a symbol starting at `t`; and where it ends.
fn frame(x: &[Complex32], t: f64, f: f64, channel: u8, refs: &[[Complex32; SYM]]) -> Option<(Packet, f64)> {
    // one crystal makes both the carrier and the chips, so the frequency error says how fast its symbols come
    let step = SYM as f64 / (1.0 + f * FS / channel_hz(channel));
    let (mut signal, mut total) = (0f64, 0f64);
    let mut points = Vec::new();
    let turned = |u: f64| at(x, u) * Complex32::from_polar(1.0, (-2.0 * std::f64::consts::PI * (f * u).fract()) as f32);
    let mut symbol = |k: usize| -> Option<u8> {
        let from = t + k as f64 * step;
        // the last chip's Q pulse reaches a chip into the next symbol
        if from + step * 33.0 / 32.0 + 1.0 > x.len() as f64 {
            return None;
        }
        let w: [Complex32; SYM] = std::array::from_fn(|n| turned(from + n as f64 * step / SYM as f64));
        let corr = |r: &[Complex32; SYM]| w.iter().zip(r).map(|(a, b)| a * b.conj()).sum::<Complex32>();
        let (s, top) = refs.iter().map(|r| corr(r).norm_sqr()).enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
        signal += (top / refs[s].iter().map(|v| v.norm_sqr()).sum::<f32>()) as f64;
        total += w.iter().map(|v| v.norm_sqr() as f64).sum::<f64>();
        // the symbol's phase, and its chips where their pulses peak: I at 2m + 1, Q at 2m + 2
        let back = Complex32::from_polar(1.0, -corr(&refs[s]).arg());
        let chip = |c: f64| turned(from + c * step / 32.0) * back;
        points.extend((0..16).map(|m| Complex32::new(chip(2.0 * m as f64 + 1.0).re, chip(2.0 * m as f64 + 2.0).im)));
        Some(s as u8)
    };
    // the rest of the preamble, then the start of frame delimiter 0xA7, low half first
    let mut k = 0;
    while symbol(k)? == 0 {
        k += 1;
        if k > 9 {
            return None;
        }
    }
    if symbol(k)? != 7 || symbol(k + 1)? != 10 {
        return None;
    }
    k += 2;
    let mut octet = |i: usize| Some(symbol(k + 2 * i)? | symbol(k + 2 * i + 1)? << 4);
    let len = (octet(0)? & 0x7F) as usize;
    if len < 5 {
        return None;
    }
    let mut bytes: Vec<u8> = (1..=len).map(&mut octet).collect::<Option<_>>()?;
    if fcs(&bytes) != 0 {
        return None;
    }
    bytes.truncate(len - 2);
    let snr = signal / (total - signal).max(signal * 1e-4);
    let end = t + (k + 2 * (len + 1)) as f64 * step;
    Some((Packet { t: t / FS, channel, offset_hz: f * FS, snr_db: 10.0 * snr.log10() as f32, bytes, chips: points }, end))
}

// ---------- the MAC header ----------

/// What a frame says of its network, all of it in the clear.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    pub pan: Option<u16>,
    /// The device sending it: a short address within the network ("0000" is a Zigbee coordinator) or its own long one.
    pub source: Option<String>,
    pub beacon: Option<Beacon>,
    /// "zigbee" or "thread", when this frame tells.
    pub kind: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Beacon {
    /// The network takes new devices now.
    pub joinable: bool,
    pub ext_pan: Option<String>,
    pub name: Option<String>,
}

fn hex(b: &[u8]) -> String {
    b.iter().rev().map(|v| format!("{v:02X}")).collect()
}

/// Reads the MAC header (IEEE 802.15.4-2015, 7.2) of a data, beacon or command frame. An acknowledgement carries
/// nothing but a number.
pub fn header(b: &[u8]) -> Option<Header> {
    let fc = u16::from_le_bytes([*b.first()?, *b.get(1)?]);
    let (typ, secured, compressed, version) = (fc & 7, fc >> 3 & 1 == 1, fc >> 6 & 1 == 1, fc >> 12 & 3);
    let (dst, src) = (fc >> 10 & 3, fc >> 14);
    if !matches!(typ, 0 | 1 | 3) || version == 3 || dst == 1 || src == 1 {
        return None;
    }
    // the sequence number can be left out only in the newest version
    let mut i = if version == 2 && fc >> 8 & 1 == 1 { 2 } else { 3 };
    let mut take = |n: usize| {
        let v = b.get(i..i + n);
        i += n;
        v
    };
    let long = |m: u16| if m == 3 { 8 } else { 2 };
    // which PAN identifiers are there: table 7-2 for the newest version, one flag before it
    let (dst_pan, src_pan) = match (version, dst, src) {
        (2, 0, 0) => (compressed, false),
        (2, _, 0) => (!compressed, false),
        (2, 0, _) => (false, !compressed),
        (2, 3, 3) => (!compressed, false),
        _ => (dst != 0, src != 0 && !(compressed && dst != 0)),
    };
    let pan16 = |v: &[u8]| u16::from_le_bytes([v[0], v[1]]);
    let mut pan = None;
    if dst_pan {
        pan = Some(pan16(take(2)?));
    }
    if dst != 0 {
        take(long(dst))?;
    }
    if src_pan {
        pan = Some(pan16(take(2)?));
    }
    let source = if src != 0 { Some(hex(take(long(src))?)) } else { None };
    // the broadcast PAN is no network's own
    let mut h = Header { pan: pan.filter(|&p| p != 0xFFFF), source, ..Default::default() };
    let rest = b.get(i..)?;
    if typ == 0 {
        // superframe specification, guaranteed time slots and pending addresses, all empty in these networks
        let fields = rest.get(..4)?;
        if fields[2] & 7 == 0 && fields[3] == 0 {
            h.beacon = beacon(&rest[4..]);
            h.kind = h.beacon.as_ref().map(|k| if k.name.is_some() { "thread" } else { "zigbee" });
        }
    } else if typ == 1 {
        h.kind = if secured {
            // Thread encrypts at this layer with a key named by its index (Zigbee does it one layer up)
            (rest.first()? >> 3 & 3 == 1).then_some("thread")
        } else {
            network_layer(rest)
        };
    }
    Some(h)
}

/// Zigbee's beacon payload (05-3474, 3.6.7: protocol 0, version 2, the long PAN identifier) or Thread's (protocol 3,
/// the network's name and long PAN identifier).
fn beacon(p: &[u8]) -> Option<Beacon> {
    match p.first()? {
        0 if p.len() >= 15 && p[1] >> 4 == 2 => {
            // room for a router or an end device, and the coordinator says so in the superframe too
            Some(Beacon { joinable: p[2] & 0x84 != 0, ext_pan: Some(hex(&p[3..11])), name: None })
        }
        3 if p.len() >= 26 => {
            let name = std::str::from_utf8(&p[2..18]).ok()?.trim_end_matches('\0');
            let shown = !name.is_empty() && !name.chars().any(char::is_control);
            shown.then(|| Beacon { joinable: p[1] & 1 == 1, ext_pan: Some(p[18..26].iter().map(|v| format!("{v:02X}")).collect()), name: Some(name.to_string()) })
        }
        _ => None,
    }
}

fn network_layer(p: &[u8]) -> Option<&'static str> {
    let first = *p.first()?;
    let second = *p.get(1)?;
    // a Zigbee network header: data or command, version 2, route discovery off or on, no reserved bits
    if first & 3 <= 1 && first >> 2 & 15 == 2 && first >> 6 <= 1 && second & 0xC0 == 0 && p.len() >= 8 {
        return Some("zigbee");
    }
    // 6LoWPAN: a compressed IPv6 header, bare or in a mesh header or a fragment. Thread sends its link messages
    // (MLE) this way, unencrypted at this layer
    (first >> 5 == 0b011 || first >> 6 == 0b10 || first >> 3 == 0b11000).then_some("thread")
}

// ---------- networks ----------

#[derive(Clone, Debug, Serialize)]
pub struct Network {
    /// "zigbee", "thread", or null when nothing told them apart yet.
    pub kind: Option<&'static str>,
    pub pan: u16,
    pub channel: u8,
    pub ext_pan: Option<String>,
    pub name: Option<String>,
    pub joinable: Option<bool>,
    /// Short addresses heard sending, in order of appearance. The long ones are the hardware's own numbers: the same
    /// devices again, and nobody's business.
    pub nodes: Vec<String>,
    pub packets: u32,
    pub snr_db: f32,
    /// Its strongest frame's frequency error, Hz.
    pub offset_hz: f64,
    pub first_s: f64,
    pub last_s: f64,
    /// Its frames' chips as QPSK points, spread over all of them.
    #[serde(skip)]
    pub chips: Vec<Complex32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub networks: Vec<Network>,
    /// Frames with a good check sequence, acknowledgements included.
    pub packets: u32,
    pub seconds: f64,
    /// The chips of the networks' frames.
    pub constellation: Option<Constellation>,
}

/// Chips kept a network.
const CHIPS: usize = 20_000;

/// The constellation of the networks' chips.
pub fn constellation(networks: &[Network]) -> Option<Constellation> {
    let mut all = Vec::new();
    networks.iter().for_each(|n| crate::constellation::keep(&mut all, &n.chips, CHIPS));
    crate::constellation::measure("oqpsk", 2, &all, &crate::constellation::square(4))
}

/// Groups frames by network.
pub fn networks(packets: &[Packet]) -> Vec<Network> {
    let mut out: Vec<Network> = Vec::new();
    for p in packets {
        let Some(h) = header(&p.bytes) else { continue };
        let Some(pan) = h.pan else { continue };
        let i = out.iter().position(|n| n.pan == pan && n.channel == p.channel).unwrap_or_else(|| {
            out.push(Network { kind: None, pan, channel: p.channel, ext_pan: None, name: None, joinable: None, nodes: Vec::new(), packets: 0, snr_db: f32::MIN, offset_hz: 0.0, first_s: p.t, last_s: p.t, chips: Vec::new() });
            out.len() - 1
        });
        let n = &mut out[i];
        n.packets += 1;
        n.last_s = p.t;
        crate::constellation::keep_burst(&mut n.chips, &p.chips, CHIPS);
        n.kind = n.kind.or(h.kind);
        if p.snr_db > n.snr_db {
            (n.snr_db, n.offset_hz) = (p.snr_db, p.offset_hz);
        }
        if let Some(s) = h.source.filter(|s| s.len() == 4 && !n.nodes.contains(s)) {
            n.nodes.push(s);
        }
        if let Some(b) = h.beacon {
            (n.joinable, n.ext_pan) = (Some(b.joinable), b.ext_pan);
            n.name = b.name.or(n.name.take());
        }
    }
    out
}

/// Zigbee and Thread on every channel inside a capture; None when no frame passed its check.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    let refs = references();
    let inside: Vec<(u8, f64)> = CHANNELS.map(|c| (c, channel_hz(c) - center_hz)).filter(|(_, off)| off.abs() + 1.2e6 <= fs / 2.0).collect();
    let (_, first) = *inside.first()?;
    let packets: Vec<Packet> = if (fs - 20e6).abs() < 1.0 {
        let all = bank(iq, fs, first);
        inside.iter().zip(&all).flat_map(|(&(c, off), y)| frames(y, c, off, &refs)).collect()
    } else {
        inside.iter().flat_map(|&(c, off)| frames(&channel(iq, fs, off), c, off, &refs)).collect()
    };
    let networks = networks(&packets);
    let constellation = constellation(&networks);
    (!packets.is_empty()).then(|| Report { networks, packets: packets.len() as u32, seconds: iq.len() as f64 / fs, constellation })
}

// ---------- a synthetic transmitter ----------

/// A frame's payload as chips: preamble, delimiter, length, the octets and their check sequence.
fn frame_chips(bytes: &[u8]) -> Vec<u8> {
    let crc = fcs(bytes);
    let head = [0, 0, 0, 0, 0xA7, bytes.len() as u8 + 2];
    head.iter().chain(bytes).chain(&crc.to_le_bytes()).flat_map(|&o| [o & 15, o >> 4]).flat_map(chips).collect()
}

/// Adds a frame to `x`, starting at `start_s`: its carrier `offset_hz` from the capture's centre with an error of
/// `ppm` in the carrier and the chips alike.
pub fn add_frame(x: &mut [Complex32], fs: f64, start_s: f64, bytes: &[u8], offset_hz: f64, ppm: f64, amp: f32) {
    let c = frame_chips(bytes);
    let rate = 2e6 * (1.0 + ppm * 1e-6);
    let f = offset_hz + 2.44e9 * ppm * 1e-6;
    let first = (start_s * fs).ceil().max(0.0) as usize;
    let last = ((start_s + (c.len() + 1) as f64 / rate) * fs) as usize;
    for (n, v) in x.iter_mut().enumerate().take(last.min(usize::MAX - 1) + 1).skip(first) {
        let t = n as f64 / fs - start_s;
        *v += wave(&c, t * rate) * Complex32::from_polar(amp, (2.0 * std::f64::consts::PI * (f * t).fract()) as f32);
    }
}

/// A Zigbee data frame from `source` to `dest`: MAC and network headers with an encrypted payload of `len` octets.
pub fn zigbee_data(pan: u16, source: u16, dest: u16, seq: u8, len: usize) -> Vec<u8> {
    let le = |v: u16| v.to_le_bytes();
    let mut b = [&[0x61, 0x88, seq][..], &le(pan), &le(dest), &le(source), &[0x48, 0x02], &le(dest), &le(source), &[30, seq]].concat();
    b.extend((0..len).map(|i| (i as u8).wrapping_mul(73) ^ seq));
    b
}

pub fn zigbee_beacon(pan: u16, source: u16, seq: u8, joinable: bool, ext_pan: [u8; 8]) -> Vec<u8> {
    let room = if joinable { 0x84 } else { 0 };
    [&[0x00, 0x80, seq][..], &pan.to_le_bytes(), &source.to_le_bytes(), &[0xFF, 0x4F, 0, 0, 0, 0x22, room], &ext_pan, &[0xFF, 0xFF, 0xFF, 0]].concat()
}

/// A Thread data frame: encrypted at the MAC, with the key's index in the clear.
pub fn thread_data(pan: u16, source: u16, dest: u16, seq: u8, len: usize) -> Vec<u8> {
    let le = |v: u16| v.to_le_bytes();
    let mut b = [&[0x69, 0x98, seq][..], &le(pan), &le(dest), &le(source), &[0x0D, seq, 0, 0, 0, 1]].concat();
    b.extend((0..len).map(|i| (i as u8).wrapping_mul(97) ^ seq));
    b
}

pub fn thread_beacon(pan: u16, source: [u8; 8], seq: u8, name: &str, ext_pan: [u8; 8]) -> Vec<u8> {
    let mut b = [&[0x00, 0xD0, seq][..], &pan.to_le_bytes(), &source, &[0xFF, 0x0F, 0, 0, 3, 0x20]].concat();
    let mut n = [0u8; 16];
    n[..name.len().min(16)].copy_from_slice(&name.as_bytes()[..name.len().min(16)]);
    b.extend(n);
    b.extend(ext_pan);
    b
}

/// Where the demo's two networks are.
pub const DEMO_CHANNEL: u8 = 25;

/// Adds the demo's home to a capture `t0` seconds into its schedule: a Zigbee network (coordinator, lamps, a plug)
/// and a Thread one on the same channel, a frame every 40 ms or so.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64) {
    let off = channel_hz(DEMO_CHANNEL) - center_hz;
    if off.abs() + 1.5e6 > fs / 2.0 {
        return;
    }
    const ZIGBEE: [(u16, f64, f32); 4] = [(0x0000, 4.0, 0.16), (0x3D51, -11.0, 0.09), (0xA2C7, 17.0, 0.12), (0x6E08, -6.0, 0.05)];
    const THREAD: [(u16, f64, f32); 2] = [(0x5400, 9.0, 0.1), (0x5401, -14.0, 0.07)];
    let every = 0.04;
    let mut k = ((t0 - 0.01) / every).ceil().max(0.0) as u64;
    while (k as f64) * every < t0 + x.len() as f64 / fs {
        let seq = k as u8;
        let (bytes, (_, ppm, amp)) = match k % 7 {
            2 => (thread_data(0x7C1D, 0x5401, 0x5400, seq, 34), THREAD[1]),
            5 => (thread_data(0x7C1D, 0x5400, 0xFFFF, seq, 60), THREAD[0]),
            6 if k % 21 == 6 => (thread_beacon(0x7C1D, [2, 0xDE, 0x30, 1, 0, 0, 0, 0x5A], seq, "Demo home", [0xDE; 8]), THREAD[0]),
            6 => (zigbee_beacon(0x1A5E, 0, seq, false, [0xD0; 8]), ZIGBEE[0]),
            i => {
                let from = ZIGBEE[[0, 1, 0, 3, 2][i as usize]];
                (zigbee_data(0x1A5E, from.0, if from.0 == 0 { 0x3D51 } else { 0 }, seq, 24 + 4 * i as usize), from)
            }
        };
        add_frame(x, fs, k as f64 * every - t0, &bytes, off, ppm, amp);
        k += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, sigma: f32, seed: u64) -> Vec<Complex32> {
        let mut s = seed | 1;
        let mut uniform = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        (0..n)
            .map(|_| {
                let r = (-2.0 * uniform().max(1e-300).ln()).sqrt() as f32 * sigma;
                Complex32::from_polar(r, (2.0 * std::f64::consts::PI * uniform()) as f32)
            })
            .collect()
    }

    #[test]
    fn chips_and_check_sequence() {
        let text = |s: u8| chips(s).iter().map(|c| c.to_string()).collect::<String>();
        // table 12-1
        assert_eq!(text(0), "11011001110000110101001000101110");
        assert_eq!(text(1), "11101101100111000011010100100010");
        assert_eq!(text(8), "10001100100101100000011101111011");
        assert_eq!(text(15), "11001001011000000111011110111000");
        // the standard's own example (7.2.10), an acknowledgement: 0100 0000 0000 0000 0101 0110, then
        // 0010 0111 1001 1110, first bit sent first
        assert_eq!(fcs(&[0x02, 0x00, 0x6A]).to_le_bytes(), [0xE4, 0x79]);
        assert_eq!(fcs(&[&b"123456789"[..], &fcs(b"123456789").to_le_bytes()].concat()), 0);
    }

    #[test]
    fn frames_with_crystal_errors_on_every_channel_of_a_capture() {
        let (fs, centre) = (20e6, 2412e6);
        let mut x = noise((0.03 * fs) as usize, 0.02, 7);
        // both crystals at the ends of what the standard allows, and a receiver's own error on top
        for (i, (ch, ppm)) in [(11u8, 50.0), (12, -50.0), (13, 0.0), (14, 21.0)].into_iter().enumerate() {
            add_frame(&mut x, fs, 0.001 + 0.006 * i as f64, &zigbee_data(0x1234, 0x0A00 + ch as u16, 0, i as u8, 100), channel_hz(ch) - centre, ppm, 0.1);
        }
        let r = report(&x, fs, centre).expect("frames");
        assert_eq!(r.packets, 4);
        let got: Vec<_> = r.networks.iter().map(|n| (n.channel, n.pan, n.kind, n.nodes.join(","))).collect();
        let want: Vec<_> = (11..=14u16).map(|c| (c as u8, 0x1234, Some("zigbee"), format!("{:04X}", 0x0A00 + c))).collect();
        assert_eq!(got, want);
        assert!((r.networks[0].offset_hz - (channel_hz(11) - centre) - 122e3).abs() < 2e3, "{}", r.networks[0].offset_hz);
    }

    #[test]
    fn weak_frames() {
        // −1 dB over the 2 MHz the signal takes: 30 long frames, most of which should come through
        let (fs, centre) = (8e6, 2473e6);
        let mut x = noise((0.2 * fs) as usize, 1.0, 3);
        // the noise's power is 2 over the whole rate; the signal's envelope is constant
        let amp = (2.0f32 * 2e6 / fs as f32).sqrt() * 10f32.powf(-1.0 / 20.0);
        for i in 0..30 {
            add_frame(&mut x, fs, 0.002 + i as f64 * 0.006, &zigbee_data(0x1234, 1, 0, i, 80), 2e6, -18.0, amp);
        }
        let n = report(&x, fs, centre).map_or(0, |r| r.packets);
        assert!(n >= 24, "{n} of 30");
    }

    #[test]
    fn the_chips_make_a_qpsk_constellation() {
        // a frame from a crystal 40 ppm off, at three levels over the noise in the 2 MHz it takes, decoded at 8 and at
        // 20 MS/s; a clean one stops where reading the chips between samples does
        let cases = [
            (8e6, 2473e6, 2e6, 8f32, 9f32, 13f32),
            (8e6, 2473e6, 2e6, 15.0, 15.0, 20.0),
            (8e6, 2473e6, 2e6, 30.0, 24.0, 33.0),
            (20e6, 2412e6, 3e6, 15.0, 14.0, 21.0),
        ];
        for (fs, centre, off, snr, least, most) in cases {
            let mut x = noise((0.012 * fs) as usize, 1.0, snr as u64);
            let amp = (2.0f32 * 2e6 / fs as f32).sqrt() * 10f32.powf(snr / 20.0);
            add_frame(&mut x, fs, 0.002, &zigbee_data(0x1234, 1, 0, 9, 80), off, 40.0, amp);
            let r = report(&x, fs, centre).expect("a frame");
            let c = r.constellation.expect("its chips");
            assert_eq!((c.modulation, c.dims), ("oqpsk", 2));
            // 16 points a symbol: the delimiter, the length, 17 octets of headers, 80 of payload and the check
            // sequence, and those of the preamble after where the search locked on
            let after = 2 + 2 * (1 + 17 + 80 + 2);
            assert!((16 * after..=16 * (after + 8)).contains(&(c.symbols as usize)), "{snr} dB: {} points", c.symbols);
            assert!((least..most).contains(&c.mer_db), "{snr} dB at {fs}: MER {}", c.mer_db);
        }
    }

    #[test]
    fn a_near_device_and_a_far_one_share_the_constellation() {
        // 10 dB apart: each frame on its own level, so the points gather as the weaker one's noise lets them
        let (fs, centre) = (8e6, 2473e6);
        let mut x = noise((0.016 * fs) as usize, 1.0, 11);
        for (i, (snr, ppm)) in [(30f32, 15.0), (20.0, -25.0), (30.0, 15.0), (20.0, -25.0)].into_iter().enumerate() {
            let amp = (2.0f32 * 2e6 / fs as f32).sqrt() * 10f32.powf(snr / 20.0);
            add_frame(&mut x, fs, 0.001 + i as f64 * 0.0035, &zigbee_data(0x1234, 1 + i as u16 % 2, 0, i as u8, 40), 2e6, ppm, amp);
        }
        let r = report(&x, fs, centre).expect("frames");
        let c = r.constellation.expect("their chips");
        assert_eq!(r.packets, 4);
        assert!((21.0..27.0).contains(&c.mer_db), "MER {}", c.mer_db);
    }

    #[test]
    fn noise_and_other_packets_give_nothing() {
        let fs = 20e6;
        let mut x = noise((0.25 * fs) as usize, 0.1, 11);
        assert!(report(&x, fs, 2437e6).is_none());
        // Wi-Fi beacons of the demo's access points
        let cs8 = crate::wifi::synth_capture(&crate::wifi::demo_aps(6), fs, 0.0, 0.0, 0.25, 5);
        for (v, w) in x.iter_mut().zip(crate::filter::cs8_to_complex(&cs8)) {
            *v = *v * 0.1 + w;
        }
        assert!(report(&x, fs, 2437e6).is_none());
    }

    #[test]
    fn headers() {
        let h = header(&zigbee_data(0xBEEF, 0x3D51, 0, 1, 20)).unwrap();
        assert_eq!((h.pan, h.source.as_deref(), h.kind), (Some(0xBEEF), Some("3D51"), Some("zigbee")));
        let h = header(&zigbee_beacon(0xBEEF, 0, 1, true, [1, 2, 3, 4, 5, 6, 7, 8])).unwrap();
        assert_eq!((h.source.as_deref(), h.kind), (Some("0000"), Some("zigbee")));
        assert_eq!(h.beacon, Some(Beacon { joinable: true, ext_pan: Some("0807060504030201".into()), name: None }));
        let h = header(&thread_data(0xBEEF, 0x5401, 0x5400, 9, 30)).unwrap();
        assert_eq!((h.source.as_deref(), h.kind), (Some("5401"), Some("thread")));
        let h = header(&thread_beacon(0xBEEF, [8, 7, 6, 5, 4, 3, 2, 1], 9, "Attic", [1, 2, 3, 4, 5, 6, 7, 8])).unwrap();
        assert_eq!((h.source.as_deref(), h.kind), (Some("0102030405060708"), Some("thread")));
        assert_eq!(h.beacon.and_then(|b| b.name).as_deref(), Some("Attic"));
        // Thread's link message from a long address to everyone: 6LoWPAN with UDP on port 19788
        let mle = [&[0x41, 0xD8, 5, 0xEF, 0xBE, 0xFF, 0xFF][..], &[1; 8], &[0x7F, 0x3B, 0x01, 0xF0, 0x4D, 0x4C, 0x4D, 0x4C, 0, 0]].concat();
        assert_eq!(header(&mle).map(|h| (h.pan, h.kind)), Some((Some(0xBEEF), Some("thread"))));
        // the 2015 version: both long addresses, the PAN left out
        let newest = [&[0x41, 0xEC, 5][..], &[2; 8], &[1; 8], &[0; 4]].concat();
        assert_eq!(header(&newest).map(|h| (h.pan, h.source)), Some((None, Some("01".repeat(8)))));
        // an acknowledgement, and a beacon request to all networks: nobody's
        assert_eq!(header(&[0x02, 0x00, 0x56]), None);
        assert_eq!(header(&[0x03, 0x08, 0x56, 0xFF, 0xFF, 0xFF, 0xFF, 7]).map(|h| h.pan), Some(None));
    }

    #[test]
    fn demo_home() {
        let (fs, centre) = (20e6, 2472e6);
        // long enough for the Thread network's beacon too, which comes from a long address
        let mut x = noise((0.85 * fs) as usize, 0.02, 1);
        add_demo(&mut x, fs, centre, 3.0);
        let r = report(&x, fs, centre).expect("networks");
        let mut got: Vec<_> = r.networks.iter().map(|n| (n.pan, n.kind, n.nodes.len())).collect();
        got.sort();
        assert_eq!(got, [(0x1A5E, Some("zigbee"), 4), (0x7C1D, Some("thread"), 2)], "{r:?}");
        assert_eq!(r.networks.iter().find_map(|n| n.name.as_deref()), Some("Demo home"));
    }
}
