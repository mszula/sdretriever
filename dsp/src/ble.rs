//! Bluetooth LE advertising. GFSK 1 Mb/s (h = 0.5), FM
//! discriminator at 4 samples per bit, correlation with the preamble and access address 0x8E89BED6, de-whitening
//! (LFSR x^7+x^4+1), CRC-24, advertising PDUs and AD structures.
//!
//! The channel number seeds the de-whitening. Recognition does not know it (it does not look at the frequency),
//! so `decode` tries the three advertising channels and lets the CRC decide.
//! Names for companies, Apple types and categories live in the UI (app/src/ble.ts); here only numbers and keys.

use std::collections::{BTreeMap, BTreeSet};

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass, resample_poly};
use crate::fm::Mixer;
use crate::remote_id::{self, Drone};
use crate::ble_sensors::{self, Sensor};

const SPB: usize = 4;
const AA: u32 = 0x8E89_BED6;
const MAX_BITS: usize = 8 * (2 + 255 + 3);
const THRESHOLD: f32 = 0.6;
const AA_ERRORS: usize = 2;

fn pattern() -> Vec<u8> {
    let mut p: Vec<u8> = (0..8).map(|i| (i % 2) as u8).collect(); // preamble 0xAA, LSB first
    p.extend((0..32).map(|i| (AA >> i & 1) as u8));
    p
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
    pub bytes: Vec<u8>,
    /// Transmitter's frequency offset, Hz (mostly the receiver's clock).
    pub freq_offset_hz: f32,
    pub level_db: f32,
}

/// Normalised correlation (DC removed) of the per-bit phase change with the preamble + access address, only where
/// `loud` says there is signal (elsewhere 0: a packet 10 dB under the channel's median is not worth the time).
fn correlation(s: &[f32], p: &[f32], loud: impl Fn(usize) -> bool) -> Vec<f32> {
    let k = p.len();
    let len = SPB * (k - 1) + 1;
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
                let v = s[n + j * SPB];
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
    let dec = (fs / (SPB as f64 * 1e6)).round() as usize;
    let mut y = Vec::with_capacity(x.len() / dec + 1);
    ComplexDecimator::new(lowpass(65, 1.0e6, fs), dec).process(&x, &mut y);
    let power: Vec<f32> = y.iter().map(|v| v.norm_sqr()).collect();
    let d: Vec<f32> = y.windows(2).map(|w| (w[1] * w[0].conj()).arg()).collect();
    let s: Vec<f32> = d.windows(SPB).map(|w| w.iter().sum()).collect(); // phase change over one bit
    let pat = pattern();
    let p: Vec<f32> = pat.iter().map(|&b| 2.0 * b as f32 - 1.0).collect();
    let mut sorted = power.clone();
    sorted.sort_by(f32::total_cmp);
    let thr = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0) * 10.0;
    let rho = correlation(&s, &p, |n| power.get(n + SPB * 8).is_some_and(|&v| v > thr));
    let whites: Vec<(u8, Vec<u8>)> = [37u8, 38, 39].iter().map(|&c| (c, whitening(c, MAX_BITS))).collect();
    let mut out = Vec::new();
    let mut seen: Vec<Vec<f32>> = Vec::new();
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
                if let Some(pk) = packet_at(&s, n0 as usize, &pat, &p, w) {
                    found = Some((*ch, pk));
                    break 'outer;
                }
            }
        }
        if let Some((channel, (bytes, a, b, nbit))) = found {
            let n0 = n;
            let stop = (n0 + SPB * nbit).min(power.len());
            let lvl = power[n0..stop].iter().sum::<f32>() / (stop - n0).max(1) as f32;
            out.push(Packet {
                t: n0 as f64 * dec as f64 / fs,
                channel,
                bytes,
                freq_offset_hz: (b / SPB as f32 / (2.0 * std::f32::consts::PI)) * (fs / dec as f64) as f32,
                level_db: 10.0 * (lvl + 1e-20).log10(),
            });
            let _ = a;
            if seen.len() < 16 {
                seen.push(d[n0.min(d.len())..stop.min(d.len())].to_vec());
            }
            end = n0 + SPB * nbit;
            n = end;
        } else {
            n += 3 * SPB;
        }
    }
    (out, seen)
}

/// Packet starting at sample n0 of the per-bit phase-change series: (PDU bytes, slope, offset, bits).
fn packet_at(s: &[f32], n0: usize, pat: &[u8], p: &[f32], w: &[u8]) -> Option<(Vec<u8>, f32, f32, usize)> {
    let k = pat.len();
    if n0 + SPB * (k + 16) > s.len() {
        return None;
    }
    // s = A·p + B over the known pattern; B is the transmitter's frequency offset
    let xs: Vec<f32> = (0..k).map(|j| s[n0 + SPB * j]).collect();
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
    let bit = |j: usize| (s[n0 + SPB * j] > b) as u8;
    let aa_err = (8..k).filter(|&j| bit(j) != pat[j]).count();
    if aa_err > AA_ERRORS {
        return None;
    }
    let len = (0..8).fold(0u16, |acc, i| acc | ((bit(k + 8 + i) ^ w[8 + i]) as u16) << i) as usize;
    let n = 16 + 8 * len + 24;
    if n0 + SPB * (k + n) > s.len() {
        return None;
    }
    let pdu: Vec<u8> = (0..n).map(|i| bit(k + i) ^ w[i]).collect();
    if !crc_ok(&pdu) {
        return None;
    }
    let bytes: Vec<u8> = pdu[..n - 24].chunks(8).map(|c| c.iter().enumerate().fold(0u8, |acc, (i, &b)| acc | b << i)).collect();
    Some((bytes, a, b, k + n))
}

/// One advertiser (by its advertising address) and what its advertisements say. Names of companies, services
/// and Apple message types are for the UI to look up; here only numbers and short keys.
#[derive(Clone, Debug, Serialize, Default)]
pub struct Device {
    pub address: String,
    /// "public", "static", "rpa" (resolvable private), "nrpa" (non-resolvable private).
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
    pub level_db: f32,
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

/// Groups packets by advertiser and reads their AD structures.
pub fn devices(packets: &[Packet]) -> Vec<Device> {
    let mut by: BTreeMap<String, (Device, Vec<f32>, Vec<f32>)> = BTreeMap::new();
    for p in packets {
        let b = &p.bytes;
        if b.len() < 2 {
            continue;
        }
        let (typ, tx) = (b[0] & 0xF, b[0] >> 6 & 1 == 1);
        let len = b[1] as usize;
        let pl = &b[2..(2 + len).min(b.len())];
        let (adv, ad): (&[u8], &[u8]) = match typ {
            0 | 2 | 4 | 6 if pl.len() >= 6 => (&pl[..6], &pl[6..]),
            // ADV_DIRECT_IND: AdvA→TargetA, SCAN_REQ: ScanA→AdvA, CONNECT_IND: InitA→AdvA
            1 | 3 | 5 if pl.len() >= 12 => (&pl[..6], &[]),
            _ => continue,
        };
        let addr = address(adv);
        let (d, levels, offsets) = by.entry(addr.clone()).or_insert_with(|| {
            let kind = if !tx {
                "public"
            } else {
                match adv[5] >> 6 {
                    3 => "static",
                    1 => "rpa",
                    0 => "nrpa",
                    _ => "random",
                }
            };
            (Device { address: addr, address_kind: kind, ..Default::default() }, Vec::new(), Vec::new())
        });
        d.packets += 1;
        *d.pdu_types.entry(PDU_NAMES[typ as usize]).or_default() += 1;
        levels.push(p.level_db);
        offsets.push(p.freq_offset_hz);
        read_ad(ad, adv, d);
        if ad.len() >= 12 {
            d.payloads.insert(ad.to_vec());
        }
    }
    let mut out: Vec<Device> = by
        .into_values()
        .map(|(mut d, l, f)| {
            d.level_db = median(l);
            d.freq_offset_hz = median(f);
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

/// What one capture of an advertising channel showed.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub packets: u32,
    /// Advertising channels (37, 38, 39) whose whitening the packets carried.
    pub channels: Vec<u8>,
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
    let devices = devices(&packets);
    let radios = devices.iter().map(|d| d.radio + 1).max().unwrap_or(0);
    let channels: BTreeSet<u8> = packets.iter().map(|p| p.channel).collect();
    let seen: Vec<&[f32]> = seen.iter().map(Vec::as_slice).collect();
    let eye = crate::constellation::eye("gfsk", &seen, SPB as f64, 0.5, Some(SPB as f64 * 1e6 / std::f64::consts::TAU));
    Some(Report { packets: packets.len() as u32, channels: channels.into_iter().collect(), seconds: (iq.len() as f64 / fs) as f32, devices, radios, eye })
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
        let mut air = pattern();
        air.extend(bits.iter().zip(&w).map(|(a, b)| a ^ b));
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
}
