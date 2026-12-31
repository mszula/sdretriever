//! Bluetooth LE advertising. GFSK 1 Mb/s (h = 0.5), FM
//! discriminator at 4 samples per bit, correlation with the preamble and access address 0x8E89BED6, de-whitening
//! (LFSR x^7+x^4+1), CRC-24, advertising PDUs and AD structures.
//!
//! The channel number seeds the de-whitening. Recognition does not know it (it does not look at the frequency),
//! so `decode` tries the three advertising channels and lets the CRC decide.
//!
//! Since Bluetooth 5 an advertisement may go on: the packet on an advertising channel only says on which of the other
//! 37 the rest follows (ble_ext.rs), at 1 Mb/s, at 2 Mb/s or in the long-range radio (ble_coded.rs). Those packets have
//! the same access address, so `scan` finds them by themselves in a capture of many channels, whether or not the one
//! that points to them was heard.
//! Names for companies, Apple types and categories live in the UI (app/src/ble.ts); here only numbers and keys.

use std::collections::{BTreeMap, BTreeSet};

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::ble_coded;
use crate::ble_ext::{self, Broadcast, Phy};
use crate::ble_sensors::{self, Sensor};
use crate::filter::{ComplexDecimator, cut_out_each, lowpass, resample_poly};
use crate::fm::Mixer;
use crate::remote_id::{self, Drone};

/// Samples a second of a channel, and a bit of 1 Mb/s in them.
const RATE: f64 = 4e6;
const SPB: usize = 4;
pub const AA: u32 = 0x8E89_BED6;
const MAX_BITS: usize = 8 * (2 + 255 + 3);
const THRESHOLD: f32 = 0.6;
const AA_ERRORS: usize = 2;

/// The preamble, 0xAA with the low bit first, one octet or two of it at 2 Mb/s, and the access address.
fn pattern(fast: bool) -> Vec<u8> {
    let mut p: Vec<u8> = (0..if fast { 16 } else { 8 }).map(|i| (i % 2) as u8).collect();
    p.extend((0..32).map(|i| (AA >> i & 1) as u8));
    p
}

/// A channel's frequency by its index: 37, 38 and 39 are the advertising ones, among the other 37.
pub fn channel_hz(channel: u8) -> f64 {
    let mhz = match channel {
        37 => 2402,
        38 => 2426,
        39 => 2480,
        0..=10 => 2404 + 2 * channel as u32,
        _ => 2406 + 2 * channel as u32,
    };
    mhz as f64 * 1e6
}

/// De-whitening sequence for a channel, bits in on-air order (Core Vol 6 Part B 3.2).
pub fn whitening(channel: u8, n: usize) -> Vec<u8> {
    let mut r: u8 = channel.reverse_bits() | 2;
    (0..n)
        .map(|_| {
            let out = r >> 7 & 1;
            if out == 1 {
                r ^= 0x11;
            }
            r <<= 1;
            out
        })
        .collect()
}

/// CRC-24 over the PDU and the received CRC: remainder 0 means the packet is intact.
pub fn crc_ok(bits: &[u8]) -> bool {
    let mut r: u32 = 0x55_5555;
    for &b in bits {
        let fb = (r >> 23) as u8 ^ b;
        r = (r << 1) & 0xFF_FFFF;
        if fb & 1 == 1 {
            r ^= 0x65B;
        }
    }
    r == 0
}

#[derive(Clone, Debug, Serialize)]
pub struct Packet {
    pub t: f64,
    pub channel: u8,
    pub phy: Phy,
    pub bytes: Vec<u8>,
    /// Transmitter's frequency offset, Hz (mostly the receiver's clock).
    pub freq_offset_hz: f32,
    pub level_db: f32,
    /// Over the channel's median power.
    pub snr_db: f32,
}

/// Normalised correlation (DC removed) of the per-bit phase change with the preamble + access address, only where
/// `loud` says there is signal (elsewhere 0: a packet 10 dB under the channel's median is not worth the time).
fn correlation(s: &[f32], p: &[f32], spb: usize, loud: impl Fn(usize) -> bool) -> Vec<f32> {
    let k = p.len();
    let len = spb * (k - 1) + 1;
    if s.len() < len {
        return Vec::new();
    }
    let pm = p.iter().sum::<f32>() / k as f32;
    (0..=s.len() - len)
        .map(|n| {
            if !loud(n) {
                return 0.0;
            }
            let (mut c, mut m1, mut m2) = (0f32, 0f32, 0f32);
            for (j, &pj) in p.iter().enumerate() {
                let v = s[n + j * spb];
                c += v * pj;
                m1 += v;
                m2 += v * v;
            }
            let var = (m2 - m1 * m1 / k as f32).max(1e-9);
            (c - pm * m1) / (k as f32 * (1.0 - pm * pm) * var).sqrt()
        })
        .collect()
}

/// IQ at `fs` with the advertising channel at `offset_hz` → packets with a good CRC.
pub fn decode(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Packet> {
    decoded(iq, fs, offset_hz).0
}

/// The packets, and the frequency over the first of them (radians a sample at 4 MS/s) for the eye.
fn decoded(iq: &[Complex32], fs: f64, offset_hz: f64) -> (Vec<Packet>, Vec<Vec<f32>>) {
    // channel to zero, ±1 MHz, 4 samples per bit (resampled first when fs is not a multiple of 4 MHz)
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let (x, fs) = if (fs / 4e6).fract().abs() > 1e-9 {
        let y = resample_poly(&x, 4000, (fs / 1e3).round() as usize);
        (y, 4e6)
    } else {
        (x, fs)
    };
    let dec = (fs / RATE).round() as usize;
    let mut y = Vec::with_capacity(x.len() / dec + 1);
    ComplexDecimator::new(lowpass(65, 1.0e6, fs), dec).process(&x, &mut y);
    heard(&y, &[37, 38, 39])
}

/// Packets of every kind of radio in a channel's samples (at 4 MS/s, brought to zero) that are whitened for one of
/// `channels`, and the frequency over the first of them.
fn heard(y: &[Complex32], channels: &[u8]) -> (Vec<Packet>, Vec<Vec<f32>>) {
    let power: Vec<f32> = y.iter().map(|v| v.norm_sqr()).collect();
    let mut sorted = power.clone();
    let middle = sorted.len() / 2;
    let noise = if sorted.is_empty() { 0.0 } else { *sorted.select_nth_unstable_by(middle, f32::total_cmp).1 };
    let packet = |channel: u8, phy: Phy, bytes: Vec<u8>, freq_offset_hz: f32, (from, to): (usize, usize)| {
        let level = power[from..to].iter().sum::<f32>() / (to - from).max(1) as f32;
        let db = |v: f32| 10.0 * (v + 1e-20).log10();
        Packet { t: from as f64 / RATE, channel, phy, bytes, freq_offset_hz, level_db: db(level), snr_db: db((level / noise.max(1e-20) - 1.0).max(0.01)) }
    };
    let mut out = Vec::new();
    let mut seen: Vec<Vec<f32>> = Vec::new();
    // 2 Mb/s is not for the advertising channels
    let fast = channels.iter().any(|&c| c < 37);
    for (a, b) in stretches(&power, noise * 2.5) {
        let d: Vec<f32> = y[a..b].windows(2).map(|w| (w[1] * w[0].conj()).arg()).collect();
        for phy in [Phy::One, Phy::Two].into_iter().take(1 + fast as usize) {
            for (channel, bytes, offset, from, to) in plain(&d, &power[a..b], noise * 10.0, phy == Phy::Two, channels) {
                if seen.len() < 16 && phy == Phy::One {
                    seen.push(d[from.min(d.len())..to.min(d.len())].to_vec());
                }
                out.push(packet(channel, phy, bytes, offset, (a + from, a + to)));
            }
        }
    }
    for f in ble_coded::frames(y, channels) {
        out.push(packet(f.channel, Phy::Coded(f.eight), f.bytes, f.offset_hz, (f.start, f.end)));
    }
    out.sort_by(|a, b| a.t.total_cmp(&b.t));
    (out, seen)
}

/// Where there is any signal over `thr`, with a little around it: the rest of the time is not worth looking at.
fn stretches(power: &[f32], thr: f32) -> Vec<(usize, usize)> {
    const BLOCK: usize = 64;
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, _) in power.chunks(BLOCK).enumerate().filter(|(_, b)| b.iter().any(|&v| v > 4.0 * thr) || b.iter().sum::<f32>() > thr * b.len() as f32) {
        let (from, to) = ((i * BLOCK).saturating_sub(2 * BLOCK), ((i + 3) * BLOCK).min(power.len()));
        match out.last_mut() {
            Some(last) if last.1 >= from => last.1 = to,
            _ => out.push((from, to)),
        }
    }
    out
}

/// Packets whose symbols are their bits: (channel, PDU, frequency offset in Hz, first and last sample). `d` is the
/// phase change from sample to sample, `thr` the power below which nothing is looked for.
fn plain(d: &[f32], power: &[f32], thr: f32, fast: bool, channels: &[u8]) -> Vec<(u8, Vec<u8>, f32, usize, usize)> {
    let spb = if fast { SPB / 2 } else { SPB };
    let s: Vec<f32> = d.windows(spb).map(|w| w.iter().sum()).collect(); // phase change over one bit
    let pat = pattern(fast);
    let p: Vec<f32> = pat.iter().map(|&b| 2.0 * b as f32 - 1.0).collect();
    let rho = correlation(&s, &p, spb, |n| power.get(n + spb * 8).is_some_and(|&v| v > thr));
    let whites: Vec<(u8, Vec<u8>)> = channels.iter().map(|&c| (c, whitening(c, MAX_BITS))).collect();
    let mut out = Vec::new();
    let mut end = 0usize;
    let mut n = 1;
    while n + 1 < rho.len() {
        let peak = rho[n] >= THRESHOLD && rho[n] >= rho[n - 1] && rho[n] >= rho[n + 1];
        if !peak || n < end {
            n += 1;
            continue;
        }
        let mut found = None;
        'outer: for dn in [0i64, -1, 1] {
            let n0 = n as i64 + dn;
            if n0 < 0 {
                continue;
            }
            for (ch, w) in &whites {
                if let Some(pk) = packet_at(&s, n0 as usize, spb, &pat, &p, w) {
                    found = Some((*ch, pk));
                    break 'outer;
                }
            }
        }
        if let Some((channel, (bytes, b, nbit))) = found {
            end = n + spb * nbit;
            out.push((channel, bytes, (b as f64 / spb as f64 * RATE / std::f64::consts::TAU) as f32, n, end.min(power.len())));
            n = end;
        } else {
            n += 3 * spb;
        }
    }
    out
}

/// Packet starting at sample n0 of the per-bit phase-change series: (PDU bytes, offset a bit, bits).
fn packet_at(s: &[f32], n0: usize, spb: usize, pat: &[u8], p: &[f32], w: &[u8]) -> Option<(Vec<u8>, f32, usize)> {
    let k = pat.len();
    if n0 + spb * (k + 16) > s.len() {
        return None;
    }
    // s = A·p + B over the known pattern; B is the transmitter's frequency offset
    let xs: Vec<f32> = (0..k).map(|j| s[n0 + spb * j]).collect();
    let (mp, mx) = (p.iter().sum::<f32>() / k as f32, xs.iter().sum::<f32>() / k as f32);
    let (mut num, mut den) = (0f32, 0f32);
    for (pj, xj) in p.iter().zip(&xs) {
        num += (pj - mp) * (xj - mx);
        den += (pj - mp) * (pj - mp);
    }
    let a = num / den;
    let b = mx - a * mp;
    if a <= 0.0 {
        return None;
    }
    let bit = |j: usize| (s[n0 + spb * j] > b) as u8;
    let aa_err = (k - 32..k).filter(|&j| bit(j) != pat[j]).count();
    if aa_err > AA_ERRORS {
        return None;
    }
    let len = (0..8).fold(0u16, |acc, i| acc | ((bit(k + 8 + i) ^ w[8 + i]) as u16) << i) as usize;
    let n = 16 + 8 * len + 24;
    if n0 + spb * (k + n) > s.len() {
        return None;
    }
    let pdu: Vec<u8> = (0..n).map(|i| bit(k + i) ^ w[i]).collect();
    if !crc_ok(&pdu) {
        return None;
    }
    let bytes: Vec<u8> = pdu[..n - 24].chunks(8).map(|c| c.iter().enumerate().fold(0u8, |acc, (i, &b)| acc | b << i)).collect();
    Some((bytes, b, k + n))
}

/// Seconds a wide capture is gone through at a time, and the longest packet (255 octets in the long-range radio).
const PIECE_S: f64 = 0.1;
const LONGEST_S: f64 = 0.018;

/// Packets on every channel that lies whole within a wide capture of `len` samples around `center_hz`, which `read`
/// gives from a given one on.
pub fn scan_by(len: usize, fs: f64, center_hz: f64, read: impl Fn(usize, &mut [Complex32])) -> Vec<Packet> {
    let channels: Vec<u8> = (0..40).filter(|&c| (channel_hz(c) - center_hz).abs() + 1e6 <= fs / 2.0).collect();
    let offsets: Vec<f64> = channels.iter().map(|&c| channel_hz(c) - center_hz).collect();
    let (piece, over) = ((PIECE_S * fs) as usize, (LONGEST_S * fs) as usize);
    let mut out = Vec::new();
    if channels.is_empty() {
        return out;
    }
    for from in (0..len).step_by(piece) {
        let n = (piece + over).min(len - from);
        let cut = cut_out_each(n, fs, &offsets, (1.0e6, 1.6e6), RATE, |at, x| read(from + at, x));
        for (&channel, y) in channels.iter().zip(&cut) {
            // what starts later is whole in the next piece
            let packets = heard(y, &[channel]).0.into_iter().filter(|p| p.t < PIECE_S);
            out.extend(packets.map(|p| Packet { t: p.t + from as f64 / fs, ..p }));
        }
    }
    out.sort_by(|a, b| a.t.total_cmp(&b.t));
    out
}

pub fn scan(iq: &[Complex32], fs: f64, center_hz: f64) -> Vec<Packet> {
    scan_by(iq.len(), fs, center_hz, |at, x| x.copy_from_slice(&iq[at..at + x.len()]))
}

/// One advertiser (by its advertising address) and what its advertisements say. Names of companies, services
/// and Apple message types are for the UI to look up; here only numbers and short keys.
#[derive(Clone, Debug, Serialize, Default)]
pub struct Device {
    /// Empty when it advertises without one.
    pub address: String,
    /// "public", "static", "rpa" (resolvable private), "nrpa" (non-resolvable private), "none".
    pub address_kind: &'static str,
    pub packets: u32,
    /// PDU type name → count.
    pub pdu_types: BTreeMap<&'static str, u32>,
    /// What kind of thing it most likely is, as a key (see `category`).
    pub category: &'static str,
    pub names: BTreeSet<String>,
    pub companies: BTreeSet<u16>,
    /// 16-bit service UUIDs listed (AD 0x02/0x03) and those carrying service data (AD 0x16).
    pub uuids: BTreeSet<u16>,
    pub service_data: BTreeSet<u16>,
    pub appearance: Option<u16>,
    pub tx_power: Option<i8>,
    /// Apple Continuity message types (0x07 Proximity Pairing, 0x09 AirPlay target, 0x10 Nearby Info, 0x12 Find My…).
    pub apple: BTreeSet<u8>,
    /// Proximity Pairing model (AirPods, Beats).
    pub apple_model: Option<u16>,
    /// Nearby Info: activity code (low nibble of the first byte), reverse-engineered and approximate.
    pub nearby_state: Option<u8>,
    pub nearby_action: Option<u8>,
    pub airplay_ip: Option<[u8; 4]>,
    /// Find My: "near" (with its owner) or "away" (broadcasting its full key), and the kind bits when away.
    pub find_my: Option<&'static str>,
    pub find_my_kind: Option<u8>,
    /// Microsoft Connected Devices Platform: device type.
    pub ms_cdp: Option<u8>,
    pub swift_pair: bool,
    /// Google Fast Pair model id (3 bytes), or 0 for an already paired accessory.
    pub fast_pair: Option<u32>,
    /// Eddystone frame type (0x40/0x41: Google Find Hub).
    pub eddystone: Option<u8>,
    pub ibeacon: Option<(String, u16, u16)>,
    /// Remote ID, gathered from its messages.
    pub drone: Option<Drone>,
    /// What a sensor measured, when its advertisements say it to everybody.
    pub sensor: Option<Sensor>,
    /// The public audio broadcast it announces.
    pub broadcast: Option<Broadcast>,
    /// Heard in the long-range radio.
    pub long_range: bool,
    /// The channel (0–39) where it last said something.
    pub channel: u8,
    pub level_db: f32,
    pub snr_db: f32,
    pub freq_offset_hz: f32,
    /// Devices with the same index are probably one radio behind several (rotating) addresses: same level and
    /// transmitter clock offset, or the same long payload. A heuristic.
    pub radio: u32,
    #[serde(skip)]
    payloads: BTreeSet<Vec<u8>>,
}

const PDU_NAMES: [&str; 16] = [
    "ADV_IND", "ADV_DIRECT_IND", "ADV_NONCONN_IND", "SCAN_REQ", "SCAN_RSP", "CONNECT_IND", "ADV_SCAN_IND",
    "ADV_EXT_IND", "?8", "?9", "?10", "?11", "?12", "?13", "?14", "?15",
];

fn address(b: &[u8]) -> String {
    b.iter().rev().map(|v| format!("{v:02X}")).collect::<Vec<_>>().join(":")
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

/// A packet's payload as its header measures it.
fn payload(p: &Packet) -> &[u8] {
    let b = &p.bytes;
    if b.len() < 2 { &[] } else { &b[2..(2 + b[1] as usize).min(b.len())] }
}

/// Groups packets by advertiser and reads their AD structures.
pub fn devices(packets: &[Packet]) -> Vec<Device> {
    // The packets of one extended advertisement share a number (ADI), and not all of them have the address. When two
    // advertisers use the same number it says nothing.
    let mut owners: BTreeMap<u16, BTreeSet<(bool, [u8; 6])>> = BTreeMap::new();
    for p in packets.iter().filter(|p| p.bytes.first().is_some_and(|b| b & 0xF == 7)) {
        if let Some(e) = ble_ext::read(payload(p)) {
            if let (Some(adi), Some(a)) = (e.adi, e.address.and_then(|a| a.try_into().ok())) {
                owners.entry(adi).or_default().insert((p.bytes[0] >> 6 & 1 == 1, a));
            }
        }
    }
    let mut by: BTreeMap<String, (Device, Vec<f32>, Vec<f32>, Vec<f32>)> = BTreeMap::new();
    for p in packets {
        let b = &p.bytes;
        if b.len() < 2 {
            continue;
        }
        let (typ, mut tx) = (b[0] & 0xF, b[0] >> 6 & 1 == 1);
        let pl = payload(p);
        let mut name = PDU_NAMES[typ as usize];
        let mut power = None;
        let owner: (bool, [u8; 6]);
        let (adv, ad): (&[u8], &[u8]) = match typ {
            0 | 2 | 4 | 6 if pl.len() >= 6 => (&pl[..6], &pl[6..]),
            // ADV_DIRECT_IND: AdvA→TargetA, SCAN_REQ: ScanA→AdvA, CONNECT_IND: InitA→AdvA
            1 | 3 | 5 if pl.len() >= 12 => (&pl[..6], &[]),
            7 => {
                let Some(e) = ble_ext::read(pl) else { continue };
                if p.channel < 37 {
                    name = "AUX_ADV_IND";
                }
                power = e.tx_power;
                let known = e.adi.and_then(|adi| owners.get(&adi)).filter(|o| o.len() == 1).and_then(|o| o.first());
                match (e.address, known) {
                    (Some(a), _) => (a, e.data),
                    (None, Some(o)) => {
                        owner = *o;
                        tx = owner.0;
                        (&owner.1, if ble_ext::whole(e.data) { e.data } else { &[] })
                    }
                    // nobody's, but it says something
                    _ if !e.data.is_empty() && ble_ext::whole(e.data) => (&[], e.data),
                    _ => continue,
                }
            }
            _ => continue,
        };
        let addr = address(adv);
        let key = if adv.is_empty() { format!("{:?}", ble_ext::read(pl).and_then(|e| e.adi)) } else { addr.clone() };
        let (d, levels, offsets, snrs) = by.entry(key).or_insert_with(|| {
            let kind = match adv.get(5).map(|v| v >> 6) {
                None => "none",
                _ if !tx => "public",
                Some(3) => "static",
                Some(1) => "rpa",
                Some(0) => "nrpa",
                _ => "random",
            };
            (Device { address: addr, address_kind: kind, ..Default::default() }, Vec::new(), Vec::new(), Vec::new())
        });
        d.packets += 1;
        *d.pdu_types.entry(name).or_default() += 1;
        d.long_range |= matches!(p.phy, Phy::Coded(_));
        if d.packets == 1 || !ad.is_empty() {
            d.channel = p.channel;
        }
        d.tx_power = power.or(d.tx_power);
        levels.push(p.level_db);
        offsets.push(p.freq_offset_hz);
        snrs.push(p.snr_db);
        read_ad(ad, adv, d);
        if ad.len() >= 12 {
            d.payloads.insert(ad.to_vec());
        }
    }
    let mut out: Vec<Device> = by
        .into_values()
        .map(|(mut d, l, f, s)| {
            d.level_db = median(l);
            d.freq_offset_hz = median(f);
            d.snr_db = median(s);
            d.broadcast = d.broadcast.take().and_then(Broadcast::settled);
            d.category = category(&d);
            d
        })
        .collect();
    out.sort_by(|a, b| b.packets.cmp(&a.packets).then(a.address.cmp(&b.address)));
    group_radios(&mut out);
    out
}

/// Union of addresses that look like one radio: level within 1.5 dB and clock offset within 2.5 kHz, or a
/// shared long payload.
fn group_radios(ds: &mut [Device]) {
    let n = ds.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut a: usize) -> usize {
        while p[a] != a {
            p[a] = p[p[a]];
            a = p[a];
        }
        a
    }
    for i in 0..n {
        for j in i + 1..n {
            let same = ((ds[i].level_db - ds[j].level_db).abs() < 1.5
                && (ds[i].freq_offset_hz - ds[j].freq_offset_hz).abs() < 2500.0)
                || ds[i].payloads.intersection(&ds[j].payloads).next().is_some();
            if same {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                parent[b] = a;
            }
        }
    }
    let mut ids: BTreeMap<usize, u32> = BTreeMap::new();
    for i in 0..n {
        let r = root(&mut parent, i);
        let next = ids.len() as u32;
        ds[i].radio = *ids.entry(r).or_insert(next);
    }
}

/// `from`: the advertiser's address, as on air.
fn read_ad(data: &[u8], from: &[u8], d: &mut Device) {
    let mut i = 0;
    while i < data.len() && data[i] != 0 {
        let n = data[i] as usize;
        if i + 1 + n > data.len() {
            break;
        }
        let (t, v) = (data[i + 1], &data[i + 2..i + 1 + n]);
        match t {
            0x08 | 0x09 => {
                d.names.insert(String::from_utf8_lossy(v).into_owned());
            }
            0x0A if !v.is_empty() => d.tx_power = Some(v[0] as i8),
            ble_ext::BROADCAST_NAME => d.broadcast.get_or_insert_default().named(v),
            0x02 | 0x03 => {
                for c in v.chunks_exact(2) {
                    d.uuids.insert(u16::from_le_bytes([c[0], c[1]]));
                }
            }
            0x16 if v.len() >= 2 => {
                let u = u16::from_le_bytes([v[0], v[1]]);
                d.service_data.insert(u);
                let body = &v[2..];
                match u {
                    0xFE2C => d.fast_pair = Some(if body.len() == 3 { (body[0] as u32) << 16 | (body[1] as u32) << 8 | body[2] as u32 } else { 0 }),
                    0xFEAA if !body.is_empty() => d.eddystone = Some(body[0]),
                    remote_id::BLE_UUID => d.drone = Drone::from_ble(d.drone.take(), body),
                    ble_sensors::BTHOME => measured(d, ble_sensors::bthome(body)),
                    ble_sensors::MIBEACON => measured(d, ble_sensors::mibeacon(body)),
                    ble_ext::BROADCAST | ble_ext::PUBLIC_BROADCAST => d.broadcast.get_or_insert_default().announced(u, body),
                    ble_sensors::ENVIRONMENT => measured(d, ble_sensors::open_thermometer(body, from)),
                    _ => {}
                }
            }
            0x19 if v.len() >= 2 => d.appearance = Some(u16::from_le_bytes([v[0], v[1]])),
            0xFF if v.len() >= 2 => {
                let cid = u16::from_le_bytes([v[0], v[1]]);
                d.companies.insert(cid);
                let body = &v[2..];
                match cid {
                    0x004C => apple(body, d),
                    0x0006 if body.len() >= 2 && body[0] == 0x01 => d.ms_cdp = Some(body[1] & 0x1F),
                    0x0006 if body.len() >= 2 && body[0] == 0x03 => d.swift_pair = true,
                    ble_sensors::RUUVI => measured(d, ble_sensors::ruuvi(body)),
                    _ => {}
                }
            }
            _ => {}
        }
        i += 1 + n;
    }
}

fn measured(d: &mut Device, s: Option<Sensor>) {
    if let Some(s) = s {
        d.sensor = Some(ble_sensors::merge(d.sensor.take(), s));
    }
}

/// Apple Continuity: TLV (type, length, data) after company ID 0x004C.
fn apple(v: &[u8], d: &mut Device) {
    let mut i = 0;
    while i + 1 < v.len() {
        let (t, n) = (v[i], v[i + 1] as usize);
        let body = &v[(i + 2).min(v.len())..(i + 2 + n).min(v.len())];
        d.apple.insert(t);
        match t {
            0x07 if body.len() >= 3 => d.apple_model = Some((body[1] as u16) << 8 | body[2] as u16),
            0x10 if !body.is_empty() => d.nearby_state = Some(body[0] & 0xF),
            0x0F if body.len() >= 2 => d.nearby_action = Some(body[1]),
            0x09 if body.len() >= 6 => d.airplay_ip = Some([body[2], body[3], body[4], body[5]]),
            0x12 if body.len() >= 22 => {
                d.find_my = Some("away");
                d.find_my_kind = Some(body[0] >> 4 & 3);
            }
            0x12 => {
                if d.find_my.is_none() {
                    d.find_my = Some("near");
                }
            }
            0x02 if body.len() >= 21 => {
                let uuid: String = body[..4].iter().map(|b| format!("{b:02x}")).collect();
                d.ibeacon = Some((uuid, u16::from_be_bytes([body[16], body[17]]), u16::from_be_bytes([body[18], body[19]])));
            }
            _ => {}
        }
        i += 2 + n;
    }
}

/// What the advertiser most likely is, as a key for the UI.
fn category(d: &Device) -> &'static str {
    let name = d.names.iter().map(|s| s.to_lowercase()).collect::<Vec<_>>().join(" ");
    let has = |k: &[&str]| k.iter().any(|w| name.contains(w));
    let appearance = d.appearance.map(|a| a >> 6);
    let svc = |u: &[u16]| u.iter().any(|x| d.service_data.contains(x));
    if d.pdu_types.keys().all(|t| *t == "SCAN_REQ" || *t == "CONNECT_IND") {
        return "scanner";
    }
    if d.drone.is_some() {
        return "drone";
    }
    if d.broadcast.is_some() {
        return "broadcast";
    }
    if d.sensor.as_ref().is_some_and(|s| !s.readings.is_empty() || s.format == "bthome") {
        return "sensor";
    }
    if d.apple.contains(&0x07) {
        return "apple_headphones";
    }
    if d.apple.contains(&0x09) {
        return "airplay_receiver";
    }
    if d.apple.contains(&0x10) && d.nearby_state == Some(0xA) {
        return "apple_watch";
    }
    if d.apple.contains(&0x10) || d.apple.contains(&0x0C) || d.apple.contains(&0x0F) {
        return "apple_device";
    }
    if d.apple.contains(&0x12) {
        return "find_my";
    }
    if !d.apple.is_empty() {
        return "apple_other";
    }
    if d.ms_cdp.is_some() {
        return "ms_cdp";
    }
    if d.swift_pair {
        return "swift_pair";
    }
    if has(&["tv", "bravia", "webos"]) || appearance == Some(5) {
        return "tv";
    }
    if d.companies.contains(&0x0087) || d.companies.contains(&0x0157) || appearance == Some(3) || has(&["watch", "band", "amazfit", "forerunner", "fenix"]) {
        return "watch";
    }
    if has(&["buds", "jbl", "bose", "jabra", "wh-", "wf-", "headphone", "speaker"]) || appearance == Some(37) {
        return "headphones";
    }
    if matches!(d.eddystone, Some(0x40 | 0x41)) {
        return "google_find_hub";
    }
    if d.uuids.contains(&0x1802) || d.uuids.contains(&0x1803) {
        return "tag";
    }
    if d.fast_pair.is_some() {
        return "fast_pair";
    }
    if svc(&[0xFEF3, 0xFCF1, 0xFE9F]) {
        return "google_android";
    }
    if d.companies.contains(&0x0075) || svc(&[0xFD5A, 0xFD69]) {
        return "samsung";
    }
    if svc(&[0xFD6F]) {
        return "exposure_notification";
    }
    if d.companies.contains(&0x038F) || svc(&[0xFE95]) {
        return "xiaomi";
    }
    if svc(&[0xFEED, 0xFEEC]) {
        return "tile";
    }
    "other"
}

/// What one capture of an advertising channel, or of many channels, showed.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub packets: u32,
    /// Channels whose whitening the packets carried: 37, 38, 39, and the others in a wide capture.
    pub channels: Vec<u8>,
    /// Channels where the packets heard on the advertising ones said that the rest follows.
    pub follows: Vec<u8>,
    pub seconds: f32,
    pub devices: Vec<Device>,
    /// Probable number of physical radios (see `Device::radio`).
    pub radios: u32,
    /// The GFSK of the packets whose CRC held, for the card.
    #[serde(skip)]
    pub eye: Option<crate::constellation::Eye>,
}

/// Where the bursts near `offset_hz` really sit: the centre of the 1 MHz stretch holding most of their energy,
/// within ±1.5 MHz. A detection can be a fragment off to one side of the channel, and the decoder's filter is
/// only ±1 MHz wide.
pub fn burst_centre(iq: &[Complex32], fs: f64, offset_hz: f64) -> f64 {
    const N: usize = 256;
    let blocks: Vec<&[Complex32]> = iq.chunks_exact(N).collect();
    if blocks.is_empty() {
        return offset_hz;
    }
    let powers: Vec<f32> = blocks.iter().map(|b| b.iter().map(|v| v.norm_sqr()).sum::<f32>()).collect();
    let thr = median(powers.clone()) * 10.0;
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(N);
    let win = crate::sweep::hann(N);
    let mut spec = vec![0f32; N];
    let mut used = 0;
    for (b, &pw) in blocks.iter().zip(&powers) {
        if pw <= thr || used >= 4000 {
            continue;
        }
        let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * *w).collect();
        fft.process(&mut buf);
        for (k, v) in buf.iter().enumerate() {
            spec[(k + N / 2) % N] += v.norm_sqr(); // bin N/2 = 0 Hz
        }
        used += 1;
    }
    if used == 0 {
        return offset_hz;
    }
    let bin = fs / N as f64;
    let freq = |k: usize| (k as f64 - (N / 2) as f64) * bin;
    let half = ((0.5e6 / bin).round() as usize).max(1);
    let mut best = (f32::MIN, offset_hz);
    for c in half..N - half {
        let f = freq(c);
        if (f - offset_hz).abs() > 1.5e6 || f.abs() > fs / 2.0 - 1.0e6 {
            continue;
        }
        let e: f32 = spec[c - half..=c + half].iter().sum();
        if e > best.0 {
            best = (e, f);
        }
    }
    best.1
}

/// Packets near `offset_hz` in the capture, grouped into devices; None when there is not a single good packet.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let found = decoded(iq, fs, offset_hz);
    let (packets, seen) = if found.0.is_empty() {
        let centre = burst_centre(iq, fs, offset_hz);
        if (centre - offset_hz).abs() > 150e3 { decoded(iq, fs, centre) } else { found }
    } else {
        found
    };
    if packets.is_empty() {
        return None;
    }
    let seen: Vec<&[f32]> = seen.iter().map(Vec::as_slice).collect();
    let eye = crate::constellation::eye("gfsk", &seen, SPB as f64, 0.5, Some(RATE / std::f64::consts::TAU));
    summed(&packets, iq.len() as f64 / fs).map(|r| Report { eye, ..r })
}

/// What a scan's packets say; None when there are none.
pub fn summed(packets: &[Packet], seconds: f64) -> Option<Report> {
    if packets.is_empty() {
        return None;
    }
    let devices = devices(packets);
    let radios = devices.iter().map(|d| d.radio + 1).max().unwrap_or(0);
    let channels: BTreeSet<u8> = packets.iter().map(|p| p.channel).collect();
    let points = |p: &Packet| if p.channel >= 37 && p.bytes[0] & 0xF == 7 { ble_ext::read(payload(p))?.aux.map(|a| a.channel) } else { None };
    let follows: BTreeSet<u8> = packets.iter().filter_map(points).collect();
    Some(Report {
        packets: packets.len() as u32,
        channels: channels.into_iter().collect(),
        follows: follows.into_iter().collect(),
        seconds: seconds as f32,
        devices,
        radios,
        eye: None,
    })
}

impl Report {
    /// Only what is meant for everybody around, public broadcasts and drones; None when there are none. It is what a scan
    /// of the band for something else tells: other people's phones and earbuds are not listed because of it.
    pub fn public(mut self) -> Option<Report> {
        self.devices.retain(|d| d.broadcast.is_some() || d.drone.is_some());
        (!self.devices.is_empty()).then_some(self)
    }
}

// ---------- packets to send, for tests and the demo ----------

/// A packet's symbols as on air: the start, then the PDU and its CRC, whitened.
fn on_air(channel: u8, pdu: &[u8], phy: Phy) -> Vec<u8> {
    let mut bits: Vec<u8> = pdu.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)).collect();
    // CRC-24 computed by running the register and appending its state (MSB first, as transmitted)
    let mut r: u32 = 0x55_5555;
    for &b in &bits {
        let fb = (r >> 23) as u8 ^ b;
        r = (r << 1) & 0xFF_FFFF;
        if fb & 1 == 1 {
            r ^= 0x65B;
        }
    }
    bits.extend((0..24).rev().map(|i| (r >> i & 1) as u8));
    let w = whitening(channel, bits.len());
    bits.iter_mut().zip(&w).for_each(|(a, b)| *a ^= b);
    match phy {
        Phy::Coded(eight) => ble_coded::air(&bits, eight),
        _ => [pattern(phy == Phy::Two), bits].concat(),
    }
}

/// A packet to send: its transmitter's clock is `ppm` fast, the carrier with it.
pub struct Outgoing<'a> {
    pub channel: u8,
    pub pdu: &'a [u8],
    pub phy: Phy,
    pub ppm: f64,
    pub amp: f32,
}

/// Adds a packet to `x`, a capture around `center_hz`, `start_s` into it, when its channel lies in it. Returns how long
/// the packet is.
pub fn add_packet(x: &mut [Complex32], fs: f64, center_hz: f64, start_s: f64, p: &Outgoing) -> f64 {
    let symbols = on_air(p.channel, p.pdu, p.phy);
    let rate = if p.phy == Phy::Two { 2e6 } else { 1e6 } * (1.0 + p.ppm * 1e-6);
    let seconds = symbols.len() as f64 / rate;
    let offset = channel_hz(p.channel) * (1.0 + p.ppm * 1e-6) - center_hz;
    if offset.abs() + 1e6 > fs / 2.0 {
        return seconds;
    }
    let wave = crate::btc::Gfsk::new(symbols, 0.5);
    let first = (start_s * fs).ceil().max(0.0) as usize;
    let last = (((start_s + seconds) * fs).max(0.0) as usize).min(x.len());
    for (i, v) in x.iter_mut().enumerate().take(last).skip(first) {
        let t = i as f64 / fs - start_s;
        if let Some(w) = wave.at(t * rate) {
            *v += w * Complex32::from_polar(p.amp, (std::f64::consts::TAU * (offset * t).fract()) as f32);
        }
    }
    seconds
}

/// Adds the demo's extended advertising to a capture, `t0` seconds into its schedule: a television's sound in a gym,
/// open to all, a cinema's, which takes a code, and a drone in the long-range radio near `lat`, `lon`.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64, lat: f64, lon: f64) {
    let end = t0 + x.len() as f64 / fs;
    for (who, (every, phy, ppm, amp)) in [(0.1, Phy::One, 7.0, 0.1), (0.1, Phy::Two, -12.0, 0.07), (0.25, Phy::Coded(true), 4.0, 0.05)].into_iter().enumerate() {
        let address = [0x10 + who as u8, 0x32, 0x54, 0x76, 0x98, 0xDA];
        for k in ((t0 / every) as i64 - 1).max(0)..=(end / every) as i64 {
            let mut at = k as f64 * every + 0.013 * who as f64 - t0;
            let channel = ((k as u64 * 7919 + 13 * who as u64) % 37) as u8;
            let adi = (who as u16 + 1) << 12 | 0x321;
            let point = ble_ext::pdu(None, adi, Some(ble_ext::Aux { channel, phy: phy.code() }), &[]);
            // the packets that point are never at 2 Mb/s
            let first = if phy == Phy::Two { Phy::One } else { phy };
            for primary in 37..40 {
                at += add_packet(x, fs, center_hz, at, &Outgoing { channel: primary, pdu: &point, phy: first, ppm, amp }) + 3e-4;
            }
            let data = match who {
                0 => ble_ext::broadcast_data(0x5D_30A1, "Gym TV 2", 0b010),
                1 => ble_ext::broadcast_data(0x91_4C07, "Cinema hall 3", 0b101),
                _ => {
                    let turn = std::f64::consts::TAU * (t0 + at) / 120.0;
                    let place = remote_id::location(lat - 0.005 + 0.001 * turn.sin(), lon - 0.007 + 0.0015 * turn.cos(), 48.0, 140.0, 6.0);
                    let pack = remote_id::pack(&[remote_id::basic_id(2, remote_id::DEMO_FAR_SERIAL), place]);
                    ble_ext::service(remote_id::BLE_UUID, &remote_id::ble_body(k as u8, &pack))
                }
            };
            let pdu = ble_ext::pdu(Some(address), adi, None, &data);
            add_packet(x, fs, center_hz, at, &Outgoing { channel, pdu: &pdu, phy, ppm, amp });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One advertising packet as on air: preamble, access address, whitened PDU + CRC, GFSK (BT 0.5, ±250 kHz).
    fn modulate(channel: u8, pdu: &[u8], fs: f64, lead: usize) -> Vec<Complex32> {
        modulate_at(channel, pdu, fs, lead, 0.0)
    }

    /// The same from a transmitter whose clock is `ppm` fast.
    fn modulate_at(channel: u8, pdu: &[u8], fs: f64, lead: usize, ppm: f64) -> Vec<Complex32> {
        let air = on_air(channel, pdu, Phy::One);
        let spb = fs / (1e6 * (1.0 + ppm * 1e-6));
        let mut out = vec![Complex32::new(0.001, 0.0); lead];
        let mut ph = 0f64;
        let a: Vec<f64> = air.iter().map(|&b| if b == 1 { 1.0 } else { -1.0 }).collect();
        for i in 0..(a.len() as f64 * spb) as usize {
            // bit j is centred on j + ½
            let t = i as f64 / spb - 0.5;
            let k = t.round() as i64;
            let f: f64 = (k - 3..=k + 3).filter(|&j| j >= 0 && (j as usize) < a.len()).map(|j| a[j as usize] * crate::constellation::gaussian_pulse(0.5, t - j as f64)).sum();
            ph += 2.0 * std::f64::consts::PI * 250e3 * f / fs;
            out.push(Complex32::from_polar(0.5, ph as f32));
        }
        out.extend(vec![Complex32::new(0.001, 0.0); lead]);
        out
    }

    #[test]
    fn crc_accepts_its_own_packets_and_rejects_a_flipped_bit() {
        let pdu = [0x42u8, 0x06, 0x89, 0x08, 0xD0, 0x3E, 0x91, 0x78];
        let x = modulate(38, &pdu, 8e6, 2000);
        let got = decode(&x, 8e6, 0.0);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].channel, 38);
        assert_eq!(got[0].bytes, pdu);
    }

    #[test]
    fn apple_find_my_advertisement_is_parsed() {
        // ADV_NONCONN_IND, random static address, AD: manufacturer 0x004C, Find My (0x12) with a short body
        let adv = [0x89u8, 0x08, 0xD0, 0x3E, 0x91, 0xF8];
        let mut pl = adv.to_vec();
        pl.extend([0x07, 0xFF, 0x4C, 0x00, 0x12, 0x02, 0x00, 0x01]);
        let mut pdu = vec![0x42u8, pl.len() as u8];
        pdu.extend(&pl);
        let x = modulate(37, &pdu, 8e6, 4000);
        let ds = devices(&decode(&x, 8e6, 0.0));
        assert_eq!(ds.len(), 1);
        let d = &ds[0];
        assert_eq!(d.address, "F8:91:3E:D0:08:89");
        assert_eq!(d.address_kind, "static");
        assert!(d.companies.contains(&0x004C) && d.apple.contains(&0x12));
        assert_eq!((d.find_my, d.category), (Some("near"), "find_my"));
    }

    #[test]
    fn a_drone_introduces_itself() {
        // Remote ID over legacy advertising: one message a packet, alternating
        let packet = |i: u8, m: &[u8; 25]| {
            let mut pl = vec![0x11u8, 0x22, 0x33, 0x44, 0x55, 0xC6];
            let body = remote_id::ble_body(i, m);
            pl.extend([body.len() as u8 + 3, 0x16, 0xFA, 0xFF]);
            pl.extend(body);
            let pdu = [&[0x42u8, pl.len() as u8], &pl[..]].concat();
            modulate(38, &pdu, 8e6, 3000)
        };
        let x = [packet(0, &remote_id::basic_id(2, remote_id::DEMO_SERIAL)), packet(1, &remote_id::location(10.5, -20.25, 60.0, 200.0, 12.0))].concat();
        let ds = devices(&decode(&x, 8e6, 0.0));
        assert_eq!((ds.len(), ds[0].category), (1, "drone"));
        let d = ds[0].drone.as_ref().unwrap();
        assert_eq!((d.id.as_deref(), d.height_m, d.heading_deg), (Some(remote_id::DEMO_SERIAL), Some(60.0), Some(200.0)));
    }

    #[test]
    fn a_thermometer_says_what_it_measured() {
        // BTHome over two packets, one reading in each, with noise and the carrier 30 kHz off
        let packet = |object: &[u8]| {
            let mut pl = vec![0x66u8, 0x55, 0x44, 0x33, 0x22, 0xC1, 0x02, 0x01, 0x06];
            pl.extend([object.len() as u8 + 4, 0x16, 0xD2, 0xFC, 0x40]);
            pl.extend(object);
            modulate(37, &[&[0x42u8, pl.len() as u8], &pl[..]].concat(), 8e6, 3000)
        };
        let mut x = [packet(&[0x02, 0xCA, 0x09]), packet(&[0x03, 0xBF, 0x13])].concat();
        let mut g = crate::voice::Lcg(9);
        for (i, v) in x.iter_mut().enumerate() {
            *v = *v * Complex32::from_polar(1.0, (std::f64::consts::TAU * 30e3 * i as f64 / 8e6) as f32) + Complex32::new(g.next(), g.next()) * 0.05;
        }
        let ds = devices(&decode(&x, 8e6, 0.0));
        assert_eq!((ds.len(), ds[0].category), (1, "sensor"));
        let s = ds[0].sensor.as_ref().unwrap();
        assert_eq!(s.readings.iter().map(|r| (r.what, r.value)).collect::<Vec<_>>(), [("temperature_C", 25.06), ("humidity", 50.55)]);
    }

    #[test]
    fn the_eye_of_a_few_packets() {
        let pdu = [0x42u8, 0x06, 0x89, 0x08, 0xD0, 0x3E, 0x91, 0x78];
        let fs = 8e6;
        // 30 kHz off, a clock 40 ppm fast, noise
        let mut x: Vec<Complex32> = (0..4).flat_map(|c| modulate_at(37 + c % 3, &pdu, fs, 3000, 40.0)).collect();
        let mut g = crate::voice::Lcg(5);
        for (i, v) in x.iter_mut().enumerate() {
            *v = *v * Complex32::from_polar(1.0, (std::f64::consts::TAU * 30e3 * i as f64 / fs) as f32) + Complex32::new(g.next(), g.next()) * 0.05;
        }
        let r = report(&x, fs, 0.0).expect("report");
        assert_eq!(r.packets, 4);
        let e = r.eye.expect("eye");
        assert!((e.deviation_hz.unwrap() / 250e3 - 1.0).abs() < 0.03, "{:?}", e.deviation_hz);
        assert!(e.error < 0.08, "{}", e.error);
    }

    #[test]
    fn decodes_at_a_rate_that_is_not_a_multiple_of_4_mhz() {
        let pdu = [0x40u8, 0x06, 1, 2, 3, 4, 5, 6];
        let x = modulate(39, &pdu, 8e6, 4000);
        // 8 → 4.56 MS/s, the app's narrow capture rate
        let y = resample_poly(&x, 57, 100);
        let got = decode(&y, 4.56e6, 0.0);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].bytes, pdu);
    }

    /// Complex noise of about unit power in each of I and Q, times `level`.
    fn noise(n: usize, level: f32, seed: u64) -> Vec<Complex32> {
        let mut g = crate::voice::Lcg(seed);
        (0..n).map(|_| Complex32::new(g.next(), g.next()) * level).collect()
    }

    #[test]
    fn the_monitor_finds_broadcasts_and_a_drone() {
        // the demo over the app's four stretches of the band, half a second each
        let fs = 20e6;
        let mut packets = Vec::new();
        for (i, center) in [2412.5e6, 2432.5e6, 2452.5e6, 2472.5e6].into_iter().enumerate() {
            let mut x = noise(10_000_000, 0.02, 4 + i as u64);
            add_demo(&mut x, fs, center, 0.5 * i as f64, 10.0, 20.0);
            let found = scan(&x, fs, center);
            assert!(found.windows(2).all(|w| w[0].t <= w[1].t) && found.iter().all(|p| (channel_hz(p.channel) - center).abs() <= 9e6));
            packets.extend(found);
        }
        let r = summed(&packets, 2.0).unwrap();
        assert!(r.follows.len() > 5, "{:?}", r.follows);
        let mut broadcasts: Vec<_> = r.devices.iter().filter_map(|d| d.broadcast.clone()).map(|b| (b.id.unwrap(), b.name.unwrap(), b.encrypted, b.high)).collect();
        broadcasts.sort();
        assert_eq!(broadcasts, [(0x5D30A1, "Gym TV 2".to_string(), Some(false), false), (0x914C07, "Cinema hall 3".to_string(), Some(true), true)]);
        let d = r.devices.iter().find(|d| d.drone.is_some()).unwrap();
        assert_eq!((d.category, d.long_range, d.drone.as_ref().unwrap().id.as_deref()), ("drone", true, Some(remote_id::DEMO_FAR_SERIAL)));
        // all of it is for everybody
        assert_eq!(r.public().unwrap().devices.len(), 3);
    }

    #[test]
    fn every_radio_on_a_data_channel() {
        let (fs, center) = (20e6, 2452.5e6);
        let address = [1, 2, 3, 4, 5, 0xC6];
        let pack = remote_id::pack(&[remote_id::basic_id(2, remote_id::DEMO_FAR_SERIAL), remote_id::location(10.5, -20.25, 60.0, 200.0, 12.0)]);
        let drone = ble_ext::service(remote_id::BLE_UUID, &remote_id::ble_body(3, &pack));
        for (i, phy) in [Phy::One, Phy::Two, Phy::Coded(true), Phy::Coded(false)].into_iter().enumerate() {
            let broadcast = ble_ext::pdu(Some(address), 0x1111, None, &ble_ext::broadcast_data(0x123456, "Hall", 0b011));
            let flight = ble_ext::pdu(Some([9, 2, 3, 4, 5, 0xC6]), 0x2222, None, &drone);
            let mut x = noise(4_000_000, 0.02, 10 + i as u64);
            // the second begins in the first tenth of a second and ends in the next one
            for (at, channel, pdu) in [(0.03, 21, &broadcast), (0.0995, 26, &flight)] {
                add_packet(&mut x, fs, center, at, &Outgoing { channel, pdu, phy, ppm: 20.0 - 13.0 * i as f64, amp: 0.1 });
            }
            let packets = scan(&x, fs, center);
            assert_eq!(packets.iter().map(|p| (p.channel, p.phy)).collect::<Vec<_>>(), [(21, phy), (26, phy)]);
            let ds = devices(&packets);
            let b = ds.iter().find_map(|d| d.broadcast.as_ref()).unwrap();
            assert_eq!((b.id, b.name.as_deref(), b.encrypted, b.standard, b.high), (Some(0x123456), Some("Hall"), Some(true), true, false));
            let d = ds.iter().find(|d| d.drone.is_some()).unwrap();
            assert_eq!((d.category, d.long_range, d.drone.as_ref().unwrap().id.as_deref()), ("drone", i > 1, Some(remote_id::DEMO_FAR_SERIAL)));
            assert_eq!(d.drone.as_ref().unwrap().lat, Some(10.5));
        }
    }

    #[test]
    fn the_pointer_belongs_to_the_advertiser() {
        let packet = |channel: u8, pdu: Vec<u8>| Packet { t: 0.0, channel, phy: Phy::One, bytes: pdu, freq_offset_hz: 0.0, level_db: -30.0, snr_db: 20.0 };
        let aux = Some(ble_ext::Aux { channel: 7, phy: 0 });
        let point = |adi: u16| packet(37, ble_ext::pdu(None, adi, aux, &[]));
        let rest = |last: u8, adi: u16| packet(7, ble_ext::pdu(Some([last, 2, 3, 4, 5, 0xC6]), adi, None, &ble_ext::ad(0x09, b"Demo")));
        let r = summed(&[point(0x1001), point(0x2002), rest(1, 0x1001), rest(2, 0x3003), rest(3, 0x3003), point(0x3003)], 1.0).unwrap();
        assert_eq!(r.follows, [7]);
        // 0x2002 is nobody's that was heard, and 0x3003 could be either's
        let counts: Vec<(u8, u32)> = r.devices.iter().map(|d| (d.address[15..].parse().unwrap(), d.packets)).collect();
        assert_eq!(counts, [(1, 2), (2, 1), (3, 1)]);
        assert_eq!(r.devices[0].pdu_types, BTreeMap::from([("ADV_EXT_IND", 1), ("AUX_ADV_IND", 1)]));
        // phones and earbuds are not for a scan that looked for something else
        assert!(r.public().is_none());
        // without an address anywhere
        let r = summed(&[packet(7, ble_ext::pdu(None, 0x1001, None, &ble_ext::broadcast_data(1, "Hall", 0)))], 1.0).unwrap();
        assert_eq!((r.devices[0].address.as_str(), r.devices[0].address_kind, r.devices[0].category), ("", "none", "broadcast"));
        assert!(r.public().is_some());
    }

    #[test]
    fn a_scan_of_noise_and_of_other_radios_is_empty() {
        let (fs, center) = (20e6, 2470.5e6);
        let mut x = noise(6_000_000, 0.1, 21);
        assert!(scan(&x, fs, center).is_empty());
        crate::wpan::add_demo(&mut x, fs, center, 0.0);
        crate::btc::add_demo(&mut x, fs, center, 0.0);
        assert!(scan(&x, fs, center).is_empty());
    }
}
