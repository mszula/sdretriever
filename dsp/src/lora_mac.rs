//! What rides on LoRa: LoRaWAN frames, Meshtastic, MeshCore and FANET packets, read only as far as they are public.
//!
//! LoRaWAN: the MAC header, device address, frame counter and port go in the clear (the payload is encrypted with
//! the device's keys); a join request names the device (DevEUI) and its join server. Downlinks from gateways have
//! inverted IQ and no CRC.
//!
//! Meshtastic: a 16-byte header in the clear (destination, sender, packet id, hop limit, channel hash, relay), then
//! the payload in AES-CTR. Nodes start on a public channel whose key is published in the firmware (`defaultpsk`):
//! anyone with the app reads it, and public maps show it. Only that channel is opened: what a node says about itself
//! (its names and hardware, position, battery and sensor readings) and the texts sent to everybody. A message to one
//! node is only counted, and packets on other channels give their header only.
//!
//! MeshCore (docs/packet_format.md and payloads.md in its repository): a header with the packet's type and route,
//! the repeaters it went through, and the payload. A node's advert is signed, not encrypted: its public key, name,
//! role and position. Messages are encrypted; read are only those on the public channel, whose key is in the project's
//! FAQ. The others, to one node or on somebody's own channel, are only counted.
//!
//! LoRa APRS: radio amateurs' packets as text ("SP0ABC-7>APLRT1,WIDE1-1:!…") after three octets `<`, FF, 01, a
//! convention of the first trackers that the others kept. Read: who sends, as what, where from, the weather, the
//! comment and bulletins to everybody; not what one station writes to another.
//!
//! FANET (protocol.md and fmac.cpp in the repository 3s1d/fanet-stm32): paragliders and hang gliders tell each other
//! where they are, and weather stations on the hills tell them the wind; all of it in the clear, for everybody
//! around. Read: tracking in the air and on the ground, the name a device gives itself, messages to everybody, weather
//! stations and thermals. Of a message to one receiver only that it was sent.

use serde::Serialize;

use crate::aprs::{self, Weather};

// ---------- AES-128, SHA-256 ----------

/// The S-box, computed rather than typed: affine transform of the inverse in GF(2⁸).
fn sbox() -> [u8; 256] {
    let mut s = [0u8; 256];
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        // p ← p·3, q ← q/3, so p·q stays 1
        p = p ^ (p << 1) ^ if p & 0x80 != 0 { 0x1b } else { 0 };
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09;
        }
        s[p as usize] = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4) ^ 0x63;
        if p == 1 {
            break;
        }
    }
    s[0] = 0x63;
    s
}

fn xtime(x: u8) -> u8 {
    x << 1 ^ if x & 0x80 != 0 { 0x1b } else { 0 }
}

pub struct Aes128 {
    sbox: [u8; 256],
    keys: [[u8; 16]; 11],
}

impl Aes128 {
    pub fn new(key: &[u8; 16]) -> Self {
        let sbox = sbox();
        let mut w = [[0u8; 4]; 44];
        for (i, word) in w.iter_mut().take(4).enumerate() {
            word.copy_from_slice(&key[4 * i..4 * i + 4]);
        }
        let mut rcon = 1u8;
        for i in 4..44 {
            let mut t = w[i - 1];
            if i % 4 == 0 {
                t = [sbox[t[1] as usize] ^ rcon, sbox[t[2] as usize], sbox[t[3] as usize], sbox[t[0] as usize]];
                rcon = xtime(rcon);
            }
            for k in 0..4 {
                w[i][k] = w[i - 4][k] ^ t[k];
            }
        }
        let mut keys = [[0u8; 16]; 11];
        for (r, k) in keys.iter_mut().enumerate() {
            for c in 0..4 {
                k[4 * c..4 * c + 4].copy_from_slice(&w[4 * r + c]);
            }
        }
        Self { sbox, keys }
    }

    /// One block in place. Byte i of the block is row i % 4, column i / 4 of the state.
    pub fn encrypt(&self, b: &mut [u8; 16]) {
        let add = |b: &mut [u8; 16], k: &[u8; 16]| b.iter_mut().zip(k).for_each(|(x, y)| *x ^= y);
        add(b, &self.keys[0]);
        for r in 1..11 {
            for x in b.iter_mut() {
                *x = self.sbox[*x as usize];
            }
            // row r moves r columns to the left
            let s = *b;
            for c in 0..4 {
                for row in 1..4 {
                    b[4 * c + row] = s[4 * ((c + row) % 4) + row];
                }
            }
            if r < 10 {
                for c in 0..4 {
                    let a = [b[4 * c], b[4 * c + 1], b[4 * c + 2], b[4 * c + 3]];
                    let t = a[0] ^ a[1] ^ a[2] ^ a[3];
                    for row in 0..4 {
                        b[4 * c + row] = a[row] ^ t ^ xtime(a[row] ^ a[(row + 1) % 4]);
                    }
                }
            }
            add(b, &self.keys[r]);
        }
    }

    /// The other way, one block in place.
    pub fn decrypt(&self, b: &mut [u8; 16]) {
        let mut inverse = [0u8; 256];
        for (i, &s) in self.sbox.iter().enumerate() {
            inverse[s as usize] = i as u8;
        }
        let add = |b: &mut [u8; 16], k: &[u8; 16]| b.iter_mut().zip(k).for_each(|(x, y)| *x ^= y);
        add(b, &self.keys[10]);
        for r in (0..10).rev() {
            let s = *b;
            for c in 0..4 {
                for row in 0..4 {
                    b[4 * ((c + row) % 4) + row] = inverse[s[4 * c + row] as usize];
                }
            }
            add(b, &self.keys[r]);
            if r == 0 {
                break;
            }
            for a in b.chunks_exact_mut(4) {
                // the inverse matrix is the forward one after this step
                let (u, v) = (xtime(xtime(a[0] ^ a[2])), xtime(xtime(a[1] ^ a[3])));
                let p = [a[0] ^ u, a[1] ^ v, a[2] ^ u, a[3] ^ v];
                let t = p[0] ^ p[1] ^ p[2] ^ p[3];
                for row in 0..4 {
                    a[row] = p[row] ^ t ^ xtime(p[row] ^ p[(row + 1) % 4]);
                }
            }
        }
    }
}

/// SHA-256 (FIPS 180-4); its constants are computed: the first 32 bits of the fractions of the primes' roots.
fn sha256(data: &[u8]) -> [u8; 32] {
    let primes: Vec<u64> = (2u64..312).filter(|n| (2..*n).take_while(|d| d * d <= *n).all(|d| n % d != 0)).collect();
    // the largest x with x^n ≤ p · 2^(32 n), whose low 32 bits are the fraction
    let root = |p: u64, n: u32| {
        let whole = |x: u128| (0..n).fold(1u128, |a, _| a * x) <= (p as u128) << (32 * n);
        (0..36).rev().fold(0u128, |x, bit| if whole(x | 1 << bit) { x | 1 << bit } else { x }) as u32
    };
    let k: Vec<u32> = primes[..64].iter().map(|&p| root(p, 3)).collect();
    let mut h: [u32; 8] = std::array::from_fn(|i| root(primes[i], 2));
    let mut m = data.to_vec();
    m.push(0x80);
    m.resize((m.len() + 8).next_multiple_of(64) - 8, 0);
    m.extend((data.len() as u64 * 8).to_be_bytes());
    for block in m.chunks_exact(64) {
        let mut w: Vec<u32> = block.chunks_exact(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).collect();
        for i in 16..64 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let (s0, s1) = (a.rotate_right(7) ^ a.rotate_right(18) ^ a >> 3, b.rotate_right(17) ^ b.rotate_right(19) ^ b >> 10);
            w.push(w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1));
        }
        let mut v = h;
        for i in 0..64 {
            let [a, b, c, _, e, f, g, last] = v;
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = last.wrapping_add(s1).wrapping_add(e & f ^ !e & g).wrapping_add(k[i]).wrapping_add(w[i]);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22)).wrapping_add(a & b ^ a & c ^ b & c);
            v.rotate_right(1);
            v[4] = v[4].wrapping_add(t1);
            v[0] = t1.wrapping_add(t2);
        }
        h.iter_mut().zip(v).for_each(|(x, y)| *x = x.wrapping_add(y));
    }
    let mut out = [0u8; 32];
    out.chunks_exact_mut(4).zip(h).for_each(|(o, x)| o.copy_from_slice(&x.to_be_bytes()));
    out
}

/// HMAC-SHA-256 with a key of up to 64 octets.
fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let pad = |with: u8| -> Vec<u8> { (0..64).map(|i| key.get(i).unwrap_or(&0) ^ with).collect() };
    sha256(&[pad(0x5C), sha256(&[&pad(0x36)[..], data].concat()).to_vec()].concat())
}

/// A text as somebody wrote it, on one line; None when the octets are no text.
fn plain(b: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(b).ok()?.trim_end_matches('\0');
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty() && !s.chars().any(char::is_control)).then_some(s)
}

/// AES-128-CTR in place; the counter is the nonce's last four bytes, big-endian (as Meshtastic's crypto library
/// counts with a 4-byte counter, and mbedTLS does over the whole block for packets this short).
pub fn aes_ctr(key: &[u8; 16], nonce: &[u8; 16], data: &mut [u8]) {
    let aes = Aes128::new(key);
    let mut ctr = *nonce;
    for chunk in data.chunks_mut(16) {
        let mut ks = ctr;
        aes.encrypt(&mut ks);
        chunk.iter_mut().zip(ks).for_each(|(d, k)| *d ^= k);
        let c = u32::from_be_bytes([ctr[12], ctr[13], ctr[14], ctr[15]]).wrapping_add(1);
        ctr[12..].copy_from_slice(&c.to_be_bytes());
    }
}

// ---------- protobuf, as far as reading a few known messages goes ----------

#[derive(Clone, Copy, Debug)]
enum Val<'a> {
    Varint(u64),
    Fixed64,
    Bytes(&'a [u8]),
    Fixed32(u32),
}

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for k in 0..10 {
        let x = *b.get(*i)?;
        *i += 1;
        v |= ((x & 0x7f) as u64) << (7 * k);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// All fields of a message, or None when the bytes are not one (a wrong key gives that almost always).
fn fields(b: &[u8]) -> Option<Vec<(u32, Val<'_>)>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let tag = varint(b, &mut i)?;
        let (field, wire) = ((tag >> 3) as u32, tag & 7);
        if field == 0 {
            return None;
        }
        let v = match wire {
            0 => Val::Varint(varint(b, &mut i)?),
            1 => {
                b.get(i..i + 8)?;
                i += 8;
                Val::Fixed64
            }
            2 => {
                let n = varint(b, &mut i)? as usize;
                let s = b.get(i..i.checked_add(n)?)?;
                i += n;
                Val::Bytes(s)
            }
            5 => {
                let s = b.get(i..i + 4)?;
                i += 4;
                Val::Fixed32(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
            }
            _ => return None,
        };
        out.push((field, v));
    }
    Some(out)
}

fn get<'a>(f: &[(u32, Val<'a>)], n: u32) -> Option<Val<'a>> {
    f.iter().rev().find(|(k, _)| *k == n).map(|(_, v)| *v)
}

fn get_varint(f: &[(u32, Val<'_>)], n: u32) -> Option<u64> {
    match get(f, n)? {
        Val::Varint(v) => Some(v),
        _ => None,
    }
}

fn get_bytes<'a>(f: &[(u32, Val<'a>)], n: u32) -> Option<&'a [u8]> {
    match get(f, n)? {
        Val::Bytes(b) => Some(b),
        _ => None,
    }
}

fn get_float(f: &[(u32, Val<'_>)], n: u32) -> Option<f32> {
    match get(f, n)? {
        Val::Fixed32(v) => Some(f32::from_bits(v)).filter(|x| x.is_finite()),
        _ => None,
    }
}

fn get_int(f: &[(u32, Val<'_>)], n: u32) -> Option<i32> {
    match get(f, n)? {
        Val::Fixed32(v) => Some(v as i32),
        Val::Varint(v) => Some(v as i32),
        _ => None,
    }
}

fn get_string(f: &[(u32, Val<'_>)], n: u32) -> Option<String> {
    get_bytes(f, n).map(|b| String::from_utf8_lossy(b).trim().to_string()).filter(|s| !s.is_empty())
}

fn put_varint(out: &mut Vec<u8>, mut x: u64) {
    while x >= 0x80 {
        out.push((x & 0x7f) as u8 | 0x80);
        x >>= 7;
    }
    out.push(x as u8);
}

pub fn pb_varint(out: &mut Vec<u8>, field: u32, v: u64) {
    put_varint(out, (field as u64) << 3);
    put_varint(out, v);
}

pub fn pb_bytes(out: &mut Vec<u8>, field: u32, b: &[u8]) {
    put_varint(out, (field as u64) << 3 | 2);
    put_varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

pub fn pb_fixed32(out: &mut Vec<u8>, field: u32, v: u32) {
    put_varint(out, (field as u64) << 3 | 5);
    out.extend_from_slice(&v.to_le_bytes());
}

// ---------- LoRaWAN ----------

#[derive(Clone, Debug, Serialize)]
pub struct LoRaWan {
    /// "join_request", "join_accept", "data_up", "confirmed_up", "data_down", "confirmed_down", "rejoin_request".
    pub mtype: &'static str,
    /// Device address, as written (most significant byte first).
    pub dev_addr: Option<String>,
    pub dev_eui: Option<String>,
    pub join_eui: Option<String>,
    pub fcnt: Option<u16>,
    pub port: Option<u8>,
    /// From the address's network ID: "ttn" (The Things Network, NetID 0x000013), "private" (NetID 0 and 1, for
    /// private and experimental networks); otherwise unknown.
    pub network: Option<&'static str>,
    pub adr: bool,
}

fn hex_rev(b: &[u8]) -> String {
    b.iter().rev().map(|x| format!("{x:02X}")).collect()
}

/// A LoRaWAN 1.x frame, checked against its type's length and direction (uplinks never have inverted IQ).
pub fn lorawan(p: &[u8], downlink: bool) -> Option<LoRaWan> {
    let mhdr = *p.first()?;
    if mhdr & 0x1f != 0 {
        // RFU bits and the major version (0 = LoRaWAN R1)
        return None;
    }
    let blank = |mtype| LoRaWan { mtype, dev_addr: None, dev_eui: None, join_eui: None, fcnt: None, port: None, network: None, adr: false };
    match (mhdr >> 5, downlink) {
        (0, false) if p.len() == 23 => Some(LoRaWan { join_eui: Some(hex_rev(&p[1..9])), dev_eui: Some(hex_rev(&p[9..17])), ..blank("join_request") }),
        (1, true) if p.len() == 17 || p.len() == 33 => Some(blank("join_accept")),
        (6, false) if p.len() == 19 || p.len() == 24 => Some(blank("rejoin_request")),
        (m @ (2 | 4), false) | (m @ (3 | 5), true) => {
            // MHDR, DevAddr, FCtrl, FCnt, FOpts, [FPort, payload], MIC
            if p.len() < 12 {
                return None;
            }
            let fopts = (p[5] & 0x0f) as usize;
            if 8 + fopts + 4 > p.len() {
                return None;
            }
            let addr = u32::from_le_bytes([p[1], p[2], p[3], p[4]]);
            let network = match addr >> 25 {
                0x13 => Some("ttn"),
                0 | 1 => Some("private"),
                _ => None,
            };
            let mtype = match m {
                2 => "data_up",
                4 => "confirmed_up",
                3 => "data_down",
                _ => "confirmed_down",
            };
            Some(LoRaWan {
                dev_addr: Some(format!("{addr:08X}")),
                fcnt: Some(u16::from_le_bytes([p[6], p[7]])),
                port: (p.len() > 8 + fopts + 4).then(|| p[8 + fopts]),
                network,
                adr: p[5] & 0x80 != 0,
                ..blank(mtype)
            })
        }
        _ => None,
    }
}

// ---------- Meshtastic ----------

/// The public default channel's key (`defaultpsk` in the firmware's Channels.h).
pub const DEFAULT_KEY: [u8; 16] = [0xd4, 0xf1, 0xbb, 0x3a, 0x20, 0x29, 0x07, 0x59, 0xf0, 0xbc, 0xff, 0xab, 0xcf, 0x4e, 0x69, 0x01];

/// An unnamed primary channel takes its modem preset's name, so these are the public channel's possible names.
const PRESETS: [&str; 9] = ["LongFast", "LongSlow", "LongMod", "MediumSlow", "MediumFast", "ShortSlow", "ShortFast", "ShortTurbo", "VLongSlow"];

const BROADCAST: u32 = 0xffff_ffff;

fn channel_hash(name: &str, key: &[u8]) -> u8 {
    name.bytes().fold(0, |a, b| a ^ b) ^ key.iter().fold(0, |a, b| a ^ b)
}

#[derive(Clone, Debug, Serialize)]
pub struct MeshUser {
    pub id: Option<String>,
    pub long_name: Option<String>,
    pub short_name: Option<String>,
    /// HardwareModel enum (mesh.proto).
    pub hw_model: Option<u32>,
    /// Config.DeviceConfig.Role.
    pub role: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Mesh {
    /// Node numbers as the apps write them ("!a1b2c3d4").
    pub from: String,
    pub to: String,
    pub broadcast: bool,
    pub id: u32,
    pub hop_limit: u8,
    pub hop_start: u8,
    pub want_ack: bool,
    pub via_mqtt: bool,
    pub channel: u8,
    /// Last byte of the node that sent this copy (firmware 2.5 on; 0 when not set).
    pub relay: u8,
    /// The public channel's name when the hash says the packet is on it.
    pub preset: Option<&'static str>,
    /// Opened with the public key (its contents parsed as a Data message).
    pub decrypted: bool,
    /// PortNum: 1 text, 3 position, 4 node info, 67 telemetry…
    pub port: Option<u32>,
    pub user: Option<MeshUser>,
    pub battery: Option<u32>,
    pub voltage: Option<f32>,
    pub temperature: Option<f32>,
    pub humidity: Option<f32>,
    pub pressure: Option<f32>,
    /// A message to everybody on the public channel.
    pub text: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub altitude_m: Option<i32>,
    /// The position is rounded on purpose, to about this far either way, m.
    pub precision_m: Option<f64>,
}

fn node(n: u32) -> String {
    format!("!{n:08x}")
}

fn nonce(id: u32, from: u32) -> [u8; 16] {
    // packet id as a 64-bit little-endian number, then the sender, then a zero extra nonce
    let mut n = [0u8; 16];
    n[..4].copy_from_slice(&id.to_le_bytes());
    n[8..12].copy_from_slice(&from.to_le_bytes());
    n
}

/// A Meshtastic packet: the header always; with `strict`, only when the public key opens it (for LoRa packets
/// whose sync word is not Meshtastic's, where a header alone proves nothing).
pub fn meshtastic(p: &[u8], strict: bool) -> Option<Mesh> {
    if p.len() < 16 {
        return None;
    }
    let u = |i: usize| u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]);
    let (to, from, id, flags) = (u(0), u(4), u(8), p[12]);
    let (hop_limit, hop_start) = (flags & 7, flags >> 5);
    if from == 0 || from == BROADCAST || (hop_start != 0 && hop_limit > hop_start) {
        return None;
    }
    let mut m = Mesh {
        from: node(from),
        to: node(to),
        broadcast: to == BROADCAST,
        id,
        hop_limit,
        hop_start,
        want_ack: flags & 0x08 != 0,
        via_mqtt: flags & 0x10 != 0,
        channel: p[13],
        relay: p[15],
        preset: PRESETS.iter().copied().find(|n| channel_hash(n, &DEFAULT_KEY) == p[13]),
        decrypted: false,
        port: None,
        user: None,
        battery: None,
        voltage: None,
        temperature: None,
        humidity: None,
        pressure: None,
        text: None,
        lat: None,
        lon: None,
        altitude_m: None,
        precision_m: None,
    };
    if m.preset.is_some() && p.len() > 16 {
        let mut body = p[16..].to_vec();
        aes_ctr(&DEFAULT_KEY, &nonce(id, from), &mut body);
        if let Some(f) = fields(&body) {
            // a Data message: its port, its payload, and nothing outside its ten fields
            let port = get_varint(&f, 1).filter(|&v| v > 0 && v < 512);
            if let Some(port) = port.filter(|_| f.iter().all(|(k, _)| *k <= 10)) {
                m.decrypted = true;
                m.port = Some(port as u32);
                let payload = get_bytes(&f, 2).unwrap_or(&[]);
                read_port(&mut m, port as u32, payload);
            }
        }
    }
    (m.decrypted || !strict).then_some(m)
}

fn read_port(m: &mut Mesh, port: u32, payload: &[u8]) {
    if port == 1 {
        // TEXT_MESSAGE; one to a single node stays between the two
        m.text = plain(payload).filter(|_| m.broadcast);
        return;
    }
    let Some(f) = fields(payload) else { return };
    match port {
        // POSITION: degrees in units of 1e-7, how many of their bits are kept
        3 if m.broadcast => {
            let at = |n: u32| get_int(&f, n).map(|v| v as f64 * 1e-7);
            if let Some((lat, lon)) = at(1).zip(at(2)).filter(|&(a, o)| (a != 0.0 || o != 0.0) && a.abs() <= 90.0 && o.abs() <= 180.0) {
                (m.lat, m.lon) = (Some(lat), Some(lon));
                m.altitude_m = get_int(&f, 3);
                // the middle of what the bits left out hold: 2³¹ units of 1e-7° on a meridian, halved for each bit kept
                m.precision_m = get_varint(&f, 23).filter(|b| (1..32).contains(b)).map(|b| 23_905_788.0 / (1u64 << b) as f64);
            }
        }
        // NODEINFO: User
        4 => {
            m.user = Some(MeshUser {
                id: get_string(&f, 1),
                long_name: get_string(&f, 2),
                short_name: get_string(&f, 3),
                hw_model: get_varint(&f, 5).map(|v| v as u32),
                role: get_varint(&f, 7).map(|v| v as u32),
            })
        }
        // TELEMETRY: device metrics (battery) or environment metrics (temperature, humidity, pressure)
        67 => {
            if let Some(d) = get_bytes(&f, 2).and_then(fields) {
                m.battery = get_varint(&d, 1).map(|v| v as u32);
                m.voltage = get_float(&d, 2);
            }
            if let Some(e) = get_bytes(&f, 3).and_then(fields) {
                m.temperature = get_float(&e, 1);
                m.humidity = get_float(&e, 2);
                m.pressure = get_float(&e, 3);
            }
        }
        _ => {}
    }
}

/// A packet on the public channel as a node sends it (for tests and the demo): header, then a Data message with
/// `port` and `payload`, encrypted with the default key.
pub fn mesh_packet(from: u32, id: u32, hops: u8, preset: &str, port: u32, payload: &[u8]) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&BROADCAST.to_le_bytes());
    p.extend_from_slice(&from.to_le_bytes());
    p.extend_from_slice(&id.to_le_bytes());
    p.push(hops << 5 | hops);
    p.push(channel_hash(preset, &DEFAULT_KEY));
    p.push(0);
    p.push((from & 0xff) as u8);
    let mut data = Vec::new();
    pb_varint(&mut data, 1, port as u64);
    pb_bytes(&mut data, 2, payload);
    pb_varint(&mut data, 9, 1);
    aes_ctr(&DEFAULT_KEY, &nonce(id, from), &mut data);
    p.extend_from_slice(&data);
    p
}

/// NODEINFO payload: a User message.
pub fn user_payload(from: u32, long_name: &str, short_name: &str, hw_model: u32) -> Vec<u8> {
    let mut u = Vec::new();
    pb_bytes(&mut u, 1, node(from).as_bytes());
    pb_bytes(&mut u, 2, long_name.as_bytes());
    pb_bytes(&mut u, 3, short_name.as_bytes());
    pb_varint(&mut u, 5, hw_model as u64);
    u
}

/// POSITION payload, with `bits` of the coordinates kept (32: all of them).
pub fn position_payload(lat: f64, lon: f64, altitude_m: i32, bits: u32) -> Vec<u8> {
    let keep = |v: f64| {
        let v = (v * 1e7).round() as i32 as u32;
        if bits < 32 { v & (u32::MAX << (32 - bits)) | 1 << (31 - bits) } else { v }
    };
    let mut p = Vec::new();
    pb_fixed32(&mut p, 1, keep(lat));
    pb_fixed32(&mut p, 2, keep(lon));
    pb_varint(&mut p, 3, altitude_m as i64 as u64);
    pb_varint(&mut p, 23, bits as u64);
    p
}

/// TELEMETRY payload with device metrics: battery level and voltage.
pub fn battery_payload(level: u32, volts: f32) -> Vec<u8> {
    let mut d = Vec::new();
    pb_varint(&mut d, 1, level as u64);
    pb_fixed32(&mut d, 2, volts.to_bits());
    let mut t = Vec::new();
    pb_bytes(&mut t, 2, &d);
    t
}

// ---------- MeshCore ----------

/// The public channel's key, as the project's FAQ gives it, and the first octet of its SHA-256, which names the channel.
const CORE_PUBLIC_KEY: [u8; 16] = [0x8b, 0x33, 0x87, 0xe9, 0xc5, 0xcd, 0xea, 0x6a, 0xc9, 0xe5, 0xed, 0xba, 0xa1, 0x15, 0xcd, 0x72];
const CORE_PUBLIC_HASH: u8 = 0x11;

/// A node as its advert introduces it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CoreNode {
    /// The first four octets of its public key.
    pub id: String,
    /// "companion", "repeater", "room" or "sensor".
    pub role: Option<&'static str>,
    pub name: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MeshCore {
    pub kind: &'static str,
    /// Repeaters the packet went through; a packet sent along a known route does not say.
    pub hops: Option<u8>,
    /// From an advert.
    pub node: Option<CoreNode>,
    /// A message on the public channel, "who: what" (the name is whatever its sender put there).
    pub text: Option<String>,
}

/// A MeshCore packet. Nothing in it says "MeshCore" (the sync word is LoRa's plain private one), so everything
/// that can be checked is: the version, the path's length, and each type's own length, which the 16-octet cipher
/// blocks fix; types that could be any bytes are not taken.
pub fn meshcore(p: &[u8]) -> Option<MeshCore> {
    let (&h, rest) = p.split_first()?;
    if h >> 6 != 0 {
        return None;
    }
    // routes 0 and 3 carry transport codes
    let flood = h & 3 < 2;
    let rest = if matches!(h & 3, 0 | 3) { rest.get(4..)? } else { rest };
    let (&path, rest) = rest.split_first()?;
    let (hash, count) = ((path >> 6) as usize + 1, path & 63);
    if hash == 4 || hash * count as usize > 64 {
        return None;
    }
    let b = rest.get(hash * count as usize..).filter(|b| b.len() <= 184)?;
    // so many octets in front, then whole cipher blocks
    let blocks = |front: usize| b.len() > front && (b.len() - front) % 16 == 0;
    let (kind, fits) = match h >> 2 & 15 {
        0 => ("request", blocks(4)),
        1 => ("response", blocks(4)),
        2 => ("message", blocks(4)),
        3 => ("ack", b.len() == 4),
        4 => ("advert", true),
        5 => ("channel_message", blocks(3)),
        6 => ("channel_data", blocks(3)),
        7 => ("login", blocks(35)),
        8 => ("path", blocks(4)),
        _ => return None,
    };
    let node = if kind == "advert" { Some(core_node(b)?) } else { None };
    let text = if kind == "channel_message" && fits { core_text(b) } else { None };
    (fits && (flood || kind != "advert" || count == 0)).then_some(MeshCore { kind, hops: flood.then_some(count), node, text })
}

/// The channel (1), a check (2), then cipher blocks with a time (4), flags (1) and the text.
fn core_text(b: &[u8]) -> Option<String> {
    if b[0] != CORE_PUBLIC_HASH || hmac(&CORE_PUBLIC_KEY, &b[3..])[..2] != b[1..3] {
        return None;
    }
    let aes = Aes128::new(&CORE_PUBLIC_KEY);
    let mut open = b[3..].to_vec();
    for block in open.as_chunks_mut::<16>().0 {
        aes.decrypt(block);
    }
    // the upper six bits of the flags: 0 for a plain text
    plain(&open[5..]).filter(|_| open[4] >> 2 == 0)
}

/// Public key (32), time (4), signature (64), then what the node says of itself, up to 32 octets.
fn core_node(b: &[u8]) -> Option<CoreNode> {
    if !(100..=132).contains(&b.len()) {
        return None;
    }
    let mut node = CoreNode { id: b[..4].iter().map(|v| format!("{v:02x}")).collect(), role: None, name: None, lat: None, lon: None };
    let Some((&flags, more)) = b[100..].split_first() else { return Some(node) };
    node.role = match flags & 15 {
        0 => None,
        1 => Some("companion"),
        2 => Some("repeater"),
        3 => Some("room"),
        4 => Some("sensor"),
        _ => return None,
    };
    if flags & 0x10 != 0 {
        let at = |i: usize| more.get(i..i + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64 * 1e-6);
        let place = at(0).zip(at(4)).filter(|&(a, o)| (a != 0.0 || o != 0.0) && a.abs() <= 90.0 && o.abs() <= 180.0);
        (node.lat, node.lon) = (place.map(|p| p.0), place.map(|p| p.1));
    }
    let skip = [(0x10, 8), (0x20, 2), (0x40, 2)].iter().filter(|(bit, _)| flags & bit != 0).map(|(_, n)| n).sum::<usize>();
    let name = more.get(skip..)?;
    if flags & 0x80 != 0 {
        // a name of 32 octets may end inside a character
        let cut = std::str::from_utf8(name).map_or_else(|e| e.valid_up_to(), |s| s.len());
        let s = std::str::from_utf8(&name[..cut]).ok().filter(|_| name.len() - cut < 4)?;
        let s = s.trim_end_matches('\0').trim();
        if s.chars().any(char::is_control) {
            return None;
        }
        node.name = Some(s.to_string()).filter(|s| !s.is_empty());
    } else if !name.is_empty() {
        return None;
    }
    Some(node)
}

/// A node's advert (tests and the demo), sent `hops` repeaters ago; its key and signature are made up.
pub fn core_advert(key: u32, role: u8, name: &str, place: (f64, f64), hops: u8) -> Vec<u8> {
    // flood route, type 4
    let mut p = vec![4 << 2 | 1, hops];
    p.extend((0..hops).map(|i| 0x31 + 17 * i));
    p.extend(key.to_be_bytes());
    p.extend((0..28u8).map(|i| i.wrapping_mul(73) ^ key as u8));
    p.extend(1_790_000_000u32.to_le_bytes());
    p.extend((0..64u8).map(|i| i.wrapping_mul(151).wrapping_add(29)));
    // a role, a position and a name
    p.push(0x90 | role);
    p.extend([place.0, place.1].into_iter().flat_map(|v| ((v * 1e6).round() as i32).to_le_bytes()));
    p.extend(name.as_bytes());
    p
}

/// A message on the public channel (tests and the demo), heard from its sender.
pub fn core_message(time: u32, text: &str) -> Vec<u8> {
    let mut b = [&time.to_le_bytes()[..], &[0], text.as_bytes()].concat();
    b.resize(b.len().next_multiple_of(16), 0);
    let aes = Aes128::new(&CORE_PUBLIC_KEY);
    for block in b.as_chunks_mut::<16>().0 {
        aes.encrypt(block);
    }
    [&[5 << 2 | 1, 0, CORE_PUBLIC_HASH][..], &hmac(&CORE_PUBLIC_KEY, &b)[..2], &b].concat()
}

// ---------- LoRa APRS ----------

const APRS_MARK: [u8; 3] = [b'<', 0xFF, 0x01];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoraAprs {
    pub call: String,
    /// As in aprs.rs: position, status, weather, message…
    pub kind: &'static str,
    /// Symbol table and code: what the station says it is.
    pub symbol: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// The position was given only roughly, about this far either way, m.
    pub ambiguity_m: Option<f64>,
    pub altitude_m: Option<f64>,
    pub weather: Option<Weather>,
    pub comment: String,
    /// "tracker" or "gateway", when the software's own name (the destination address) tells.
    pub device: Option<&'static str>,
    /// Digipeaters it has been through.
    pub hops: u8,
}

/// Reads an amateur station's packet.
pub fn lora_aprs(p: &[u8]) -> Option<LoraAprs> {
    let f = aprs::from_text(p.strip_prefix(&APRS_MARK)?)?;
    // the call sign: letters and digits with a number after a dash at most; of what a gateway passes on, its sender's
    let k = aprs::parse(&f);
    let call = k.source.as_str();
    if !(3..=9).contains(&call.len()) || !call.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'-') {
        return None;
    }
    // aprs.org's list of software: trackers and gateways of the common LoRa firmwares
    let device = match f.dest.as_str() {
        d if d.starts_with("APLRG") || d.starts_with("APLG") => Some("gateway"),
        d if d.starts_with("APLRT") || d.starts_with("APLT") => Some("tracker"),
        _ => None,
    };
    let hops = f.path.iter().filter(|(_, used)| *used).count() as u8;
    // a bulletin is for everybody, a message for whom it names
    let comment = match k.message {
        Some(m) if m.to.starts_with("BLN") => m.text,
        Some(_) => String::new(),
        None => k.comment,
    };
    // an object's place is not its reporter's
    let own = k.name.is_none();
    Some(LoraAprs {
        call: call.to_string(),
        kind: k.kind,
        symbol: k.symbol,
        lat: k.lat.filter(|_| own),
        lon: k.lon.filter(|_| own),
        ambiguity_m: k.ambiguity_m.filter(|_| own),
        altitude_m: k.altitude_m.filter(|_| own),
        weather: k.weather,
        comment,
        device,
        hops,
    })
}

/// A packet as LoRa APRS sends it, for the synthetic transmitters.
pub fn aprs_payload(text: &str) -> Vec<u8> {
    [&APRS_MARK, text.as_bytes()].concat()
}

// ---------- FANET ----------

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fanet {
    /// Manufacturer and device number, "11:2A3B".
    pub address: String,
    /// "tracking", "name", "service", "ground", "thermal", "message" or "other".
    pub kind: &'static str,
    /// The same words as in adsl.rs.
    pub category: Option<&'static str>,
    /// What the device calls itself; many pilots put their own name there.
    pub name: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// As the instrument has it, m; the protocol does not say above what.
    pub alt_m: Option<f32>,
    pub speed_ms: Option<f32>,
    /// A thermal's is its average.
    pub climb_ms: Option<f32>,
    pub track_deg: Option<f32>,
    /// Weather stations.
    pub temp_c: Option<f32>,
    pub humidity: Option<f32>,
    pub pressure_hpa: Option<f32>,
    /// Weather stations and thermals; the wind comes from `wind_deg`.
    pub wind_ms: Option<f32>,
    pub gust_ms: Option<f32>,
    pub wind_deg: Option<f32>,
    /// On the ground: "walking", "vehicle", "bike", "boat", "needs_ride", "landed", "needs_help" (technical support),
    /// "needs_medical_help", "distress" or "other".
    pub state: Option<&'static str>,
    /// A message to everybody around.
    pub text: Option<String>,
}

/// Units a degree of latitude and of longitude; ADS-L took them over.
const FANET_DEGREE: (f64, f64) = (93206.0, 46603.0);

/// The low seven bits, five times as much when the eighth is set.
fn fanet_scaled(b: u8) -> f32 {
    (b & 0x7F) as f32 * if b & 0x80 != 0 { 5.0 } else { 1.0 }
}

/// The whole circle in an octet.
fn fanet_heading(b: u8) -> f32 {
    b as f32 * 360.0 / 256.0
}

fn fanet_place(b: &[u8]) -> (Option<f64>, Option<f64>) {
    let at = |i: usize| (i32::from_le_bytes([0, b[i], b[i + 1], b[i + 2]]) >> 8) as f64;
    (Some(at(0) / FANET_DEGREE.0), Some(at(3) / FANET_DEGREE.1))
}

/// Metres in eleven bits, four times as much when the twelfth is set.
fn fanet_altitude(v: u16) -> f32 {
    (v & 0x7FF) as f32 * if v & 0x800 != 0 { 4.0 } else { 1.0 }
}

/// 0.1 m/s in seven bits with a sign, five times as much when the eighth is set.
fn fanet_climb(b: u8) -> f32 {
    ((b << 1) as i8 >> 1) as f32 * if b & 0x80 != 0 { 0.5 } else { 0.1 }
}

/// Reads a packet that came with FANET's sync word and a good CRC.
pub fn fanet(p: &[u8]) -> Option<Fanet> {
    let (&[head, maker, lo, hi], mut b) = p.split_first_chunk::<4>()?;
    let id = u16::from_le_bytes([lo, hi]);
    // nobody has these numbers
    if matches!(maker, 0 | 0xFF) || matches!(id, 0 | 0xFFFF) {
        return None;
    }
    let mut to_one = false;
    if head & 0x80 != 0 {
        // an extended header: for one receiver, and signed
        let (&ext, rest) = b.split_first()?;
        to_one = ext & 0x20 != 0;
        b = rest.get(if ext & 0x20 != 0 { 3 } else { 0 } + if ext & 0x10 != 0 { 4 } else { 0 }..)?;
    }
    let mut f = Fanet {
        address: format!("{maker:02X}:{id:04X}"),
        kind: "other",
        category: None,
        name: None,
        lat: None,
        lon: None,
        alt_m: None,
        speed_ms: None,
        climb_ms: None,
        track_deg: None,
        temp_c: None,
        humidity: None,
        pressure_hpa: None,
        wind_ms: None,
        gust_ms: None,
        wind_deg: None,
        state: None,
        text: None,
    };
    let kmh = |v: f32| Some(v / 3.6);
    match head & 0x3F {
        1 => {
            let b = b.get(..11)?;
            f.kind = "tracking";
            (f.lat, f.lon) = fanet_place(b);
            let v = u16::from_le_bytes([b[6], b[7]]);
            let crafts = ["other", "paraglider", "hang_glider", "balloon", "glider", "light", "helicopter", "drone"];
            f.category = Some(crafts[(v >> 12 & 7) as usize]);
            f.alt_m = Some(fanet_altitude(v));
            f.speed_ms = kmh(fanet_scaled(b[8]) * 0.5);
            f.climb_ms = Some(fanet_climb(b[9]));
            f.track_deg = Some(fanet_heading(b[10]));
        }
        2 => {
            f.kind = "name";
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            let name: String = String::from_utf8_lossy(&b[..end]).chars().filter(|c| !c.is_control()).collect();
            f.name = Some(name.trim().to_string()).filter(|n| !n.is_empty());
        }
        3 => {
            f.kind = "message";
            // a subheader first, 0 for a plain message
            f.text = b.split_first().filter(|(sub, _)| **sub == 0 && !to_one).and_then(|(_, text)| plain(text));
        }
        4 => fanet_service(b, &mut f)?,
        7 => {
            f.kind = "ground";
            (f.lat, f.lon) = fanet_place(b.get(..7)?);
            f.state = Some(match b.get(6)? >> 4 {
                1 => "walking",
                2 => "vehicle",
                3 => "bike",
                4 => "boat",
                8 => "needs_ride",
                9 => "landed",
                12 => "needs_help",
                13 => "needs_medical_help",
                // called for by hand, or by the device itself
                14 | 15 => "distress",
                _ => "other",
            });
        }
        9 => {
            let b = b.get(..11)?;
            f.kind = "thermal";
            (f.lat, f.lon) = fanet_place(b);
            f.alt_m = Some(fanet_altitude(u16::from_le_bytes([b[6], b[7]])));
            f.climb_ms = Some(fanet_climb(b[8]));
            f.wind_ms = kmh(fanet_scaled(b[9]) * 0.5);
            f.wind_deg = Some(fanet_heading(b[10]));
        }
        // acknowledgements, landmarks, settings, what the device is made of
        0 | 5 | 6 | 8 | 10 => {}
        _ => return None,
    }
    Some(f)
}

/// A service packet: a gateway to the internet, a weather station, or both. Its first octet says what follows.
fn fanet_service(b: &[u8], f: &mut Fanet) -> Option<()> {
    let has = |bit: u8| b[0] >> bit & 1 == 1;
    let head = 1 + (*b.first()? & 1) as usize;
    let data = [(6, 1), (5, 3), (4, 1), (3, 2), (1, 1)].iter().map(|&(bit, len)| if has(bit) { len } else { 0 }).sum::<usize>();
    let mut b = b.get(head..)?;
    // the place is always there with weather; whether a gateway without any may leave it out, the text leaves open
    if b.len() >= 6 + data {
        (f.lat, f.lon) = fanet_place(b);
        b = &b[6..];
    } else if b.len() != data {
        return None;
    }
    f.kind = "service";
    let mut next = || {
        let (&v, rest) = b.split_first().unwrap_or((&0, &[]));
        b = rest;
        v
    };
    if has(6) {
        f.temp_c = Some(next() as i8 as f32 * 0.5);
    }
    if has(5) {
        f.wind_deg = Some(fanet_heading(next()));
        f.wind_ms = Some(fanet_scaled(next()) * 0.2 / 3.6);
        f.gust_ms = Some(fanet_scaled(next()) * 0.2 / 3.6);
    }
    if has(4) {
        f.humidity = Some(next() as f32 * 0.4).filter(|h| *h <= 100.0);
    }
    if has(3) {
        f.pressure_hpa = Some(430.0 + u16::from_le_bytes([next(), next()]) as f32 / 10.0);
    }
    Some(())
}

/// A FANET packet of a kind (its number in the protocol) from a made-up device, for tests and the demo.
pub fn fanet_payload(maker: u8, id: u16, kind: u8, body: &[u8]) -> Vec<u8> {
    [&[kind, maker], &id.to_le_bytes()[..], body].concat()
}

fn fanet_put_place(lat: f64, lon: f64) -> Vec<u8> {
    let of = |v: f64, per_degree: f64| (v * per_degree).round() as i32;
    [&of(lat, FANET_DEGREE.0).to_le_bytes()[..3], &of(lon, FANET_DEGREE.1).to_le_bytes()[..3]].concat()
}

/// A value in seven bits, in fives with the eighth set when it takes that.
fn fanet_put_scaled(v: f64) -> u8 {
    let v = v.round();
    if v.abs() > 63.0 { 0x80 | ((v / 5.0).round() as i8 as u8 & 0x7F) } else { v as i8 as u8 & 0x7F }
}

/// The body of a tracking packet (type 1); `craft`: 1 paraglider, 2 hang glider, 4 glider…
pub fn fanet_tracking(craft: u8, lat: f64, lon: f64, alt_m: f64, speed_ms: f64, climb_ms: f64, track_deg: f64) -> Vec<u8> {
    let alt = if alt_m > 2047.0 { 0x800 | (alt_m / 4.0).round() as u16 & 0x7FF } else { alt_m.round() as u16 };
    let mut b = fanet_put_place(lat, lon);
    // the top bit: it may be shown on the internet
    b.extend((0x8000 | (craft as u16) << 12 | alt).to_le_bytes());
    b.extend([fanet_put_scaled(speed_ms * 3.6 / 0.5), fanet_put_scaled(climb_ms / 0.1), (track_deg * 256.0 / 360.0).round() as i32 as u8]);
    b
}

/// The body of a weather station's service packet (type 4); wind as the mean, gusts and where it comes from.
pub fn fanet_weather(lat: f64, lon: f64, temp_c: f64, wind: (f64, f64, f64), humidity: f64, pressure_hpa: f64) -> Vec<u8> {
    let mut b = vec![0b0111_1000];
    b.extend(fanet_put_place(lat, lon));
    b.push((temp_c * 2.0).round() as i8 as u8);
    b.extend([(wind.2 * 256.0 / 360.0).round() as i32 as u8, fanet_put_scaled(wind.0 * 3.6 / 0.2), fanet_put_scaled(wind.1 * 3.6 / 0.2)]);
    b.push((humidity / 0.4).round() as u8);
    b.extend((((pressure_hpa - 430.0) * 10.0).round() as u16).to_le_bytes());
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn meshcore_nodes_and_traffic() {
        let m = meshcore(&core_advert(0xA1B2_C3D4, 2, "Hilltop", (10.25, -20.5), 3)).expect("advert");
        assert_eq!((m.kind, m.hops), ("advert", Some(3)));
        assert_eq!(m.node, Some(CoreNode { id: "a1b2c3d4".into(), role: Some("repeater"), name: Some("Hilltop".into()), lat: Some(10.25), lon: Some(-20.5) }));
        // zeros are a node that does not know
        assert_eq!(meshcore(&core_advert(1, 1, "Demo", (0.0, 0.0), 0)).and_then(|m| m.node?.lat), None);
        // a message along a known route: two hashes of two octets left to go, then addresses, MAC and two blocks
        let msg = [&[2 << 2 | 2, 1 << 6 | 2, 1, 2, 3, 4, 0xAA, 0xBB, 5, 6][..], &[0x77; 32]].concat();
        assert_eq!(meshcore(&msg), Some(MeshCore { kind: "message", hops: None, node: None, text: None }));
        // with transport codes; an acknowledgement
        assert_eq!(meshcore(&[3 << 2, 9, 9, 9, 9, 0, 1, 2, 3, 4]).map(|m| (m.kind, m.hops)), Some(("ack", Some(0))));
    }

    #[test]
    fn meshcore_public_channel() {
        // encrypted and signed by openssl and Python's hmac with the FAQ's key, not by this file
        let b = unhex("1141051433f0e473233d1a453a79ad5c7c7f2a72edc4869b1ec85df82e77550ba178ddba750fa4dc77eb0d4f5f70bc903b5b3b");
        let packet = |b: &[u8]| [&[5 << 2 | 1, 0][..], b].concat();
        let m = meshcore(&packet(&b)).expect("message");
        assert_eq!((m.kind, m.text.as_deref()), ("channel_message", Some("Demo Alice: anybody on the hill? ż")));
        assert_eq!(meshcore(&core_message(1_790_000_000, "Demo Alice: anybody on the hill? ż")).unwrap(), m);
        // another channel's, one with a wrong check, and a message to one node: only that there was one
        let mut other = b.clone();
        other[0] ^= 1;
        assert_eq!(meshcore(&packet(&other)).map(|m| (m.kind, m.text)), Some(("channel_message", None)));
        let mut broken = b.clone();
        broken[20] ^= 1;
        assert_eq!(meshcore(&packet(&broken)).map(|m| m.text), Some(None));
    }

    #[test]
    fn sha256_and_hmac_match_their_standards() {
        let hex = |b: [u8; 32]| b.iter().map(|v| format!("{v:02x}")).collect::<String>();
        // FIPS 180-4's "abc", a message whose padding takes another block, RFC 4231's second case
        assert_eq!(hex(sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(sha256(&[b'a'; 119])), "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb");
        assert_eq!(hex(hmac(b"Jefe", b"what do ya want for nothing?")), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        assert_eq!(sha256(&CORE_PUBLIC_KEY)[0], CORE_PUBLIC_HASH);
    }

    #[test]
    fn fanet_tracking_by_the_protocol() {
        // an octet at a time as protocol.md lays them out: 10° N 20° E, a hang glider (2) at 4 · 600 m, 5 · 0.5 · 20
        // km/h, −0.1 · 12 m/s, east, with a turn rate and the pressure's correction at the end
        let (lat, lon) = (932_060i32.to_le_bytes(), 932_060i32.to_le_bytes());
        let v = (1u16 << 15 | 2 << 12 | 1 << 11 | 600).to_le_bytes();
        let p = [&[0x41, 0xDE, 0x3B, 0x2A][..], &lat[..3], &lon[..3], &v, &[0x80 | 20, 0x7F & -12i8 as u8, 64, 0, 0]].concat();
        let f = fanet(&p).expect("tracking");
        assert_eq!((&f.address[..], f.kind, f.category), ("DE:2A3B", "tracking", Some("hang_glider")));
        assert_eq!((f.lat, f.lon, f.alt_m, f.track_deg), (Some(10.0), Some(20.0), Some(2400.0), Some(90.0)));
        assert!((f.speed_ms.unwrap() - 50.0 / 3.6).abs() < 1e-4 && (f.climb_ms.unwrap() + 1.2).abs() < 1e-4);
        // 24 bits with a sign just hold the globe
        assert!(90.0 * FANET_DEGREE.0 < 8_388_608.0 && 180.0 * FANET_DEGREE.1 < 8_388_608.0 && 90.01 * FANET_DEGREE.0 > 8_388_608.0);
        // for one receiver and signed: the payload comes nine octets later
        let long = [&[0x81, 0xDE, 0x3B, 0x2A, 0x70, 1, 2, 3, 9, 9, 9, 9][..], &p[4..]].concat();
        assert_eq!(fanet(&long), Some(f));
        // and back through the builder
        let f = fanet(&fanet_payload(0xDE, 7, 1, &fanet_tracking(1, -33.25, -70.5, 1234.0, 10.0, 7.5, 200.0))).unwrap();
        assert!((f.lat.unwrap() + 33.25).abs() < 1e-5 && (f.lon.unwrap() + 70.5).abs() < 2e-5);
        assert_eq!((f.alt_m, f.climb_ms, f.category), (Some(1234.0), Some(7.5), Some("paraglider")));
        assert!((f.speed_ms.unwrap() - 10.0).abs() < 0.4 && (f.track_deg.unwrap() - 200.0).abs() < 1.0);
    }

    #[test]
    fn fanet_weather_names_and_people() {
        let read = |kind: u8, body: &[u8]| fanet(&fanet_payload(0xDE, 0x2A3B, kind, body));
        let w = read(4, &fanet_weather(1.5, -2.5, -3.5, (5.0, 9.0, 270.0), 64.0, 931.2)).unwrap();
        assert_eq!((w.kind, w.temp_c, w.humidity), ("service", Some(-3.5), Some(64.0)));
        assert_eq!((w.pressure_hpa, w.wind_deg), (Some(931.2), Some(270.0)));
        assert!((w.wind_ms.unwrap() - 5.0).abs() < 0.15 && (w.gust_ms.unwrap() - 9.0).abs() < 0.15 && (w.lat.unwrap() - 1.5).abs() < 1e-5);
        // a gateway with and without its place, one with an octet more in front and its battery at the end
        let place = fanet_put_place(1.5, -2.5);
        assert_eq!(read(4, &[0x80]).map(|f| (f.kind, f.lat)), Some(("service", None)));
        assert!(read(4, &[&[0x80][..], &place].concat()).unwrap().lat.is_some());
        let f = read(4, &[&[0x43, 0][..], &place, &[43, 9]].concat()).unwrap();
        assert_eq!((f.temp_c, f.humidity, f.lat.is_some()), (Some(21.5), None, true));
        assert_eq!(read(4, &[0x78, 1, 2, 3]), None);

        assert_eq!(read(2, b"Demo\0rest").unwrap().name.as_deref(), Some("Demo"));
        assert_eq!(read(2, b"").unwrap().name, None);
        // a message to everybody; one to a single device is only counted
        let f = read(3, b"\0wind is picking up").unwrap();
        assert_eq!((f.kind, f.text.as_deref()), ("message", Some("wind is picking up")));
        let one = fanet(&[&[0x83, 0xDE, 0x3B, 0x2A, 0x20, 0xDE, 7, 0][..], b"\0meet me at the bar"].concat()).unwrap();
        assert_eq!((one.kind, one.text), ("message", None));
        assert_eq!(read(3, &[0, 0xFF, 0xFE, 1]).unwrap().text, None);
        // somebody on the ground
        let states = ["other", "walking", "vehicle", "bike", "boat", "other", "other", "other", "needs_ride", "landed"];
        let calls = ["other", "other", "needs_help", "needs_medical_help", "distress", "distress"];
        for (n, state) in states.into_iter().chain(calls).enumerate().map(|(n, s)| (n as u8, s)) {
            let f = read(7, &[&place[..], &[n << 4 | 1]].concat()).unwrap();
            assert_eq!((f.kind, f.state, f.lat.map(f64::round), f.lon.map(f64::round)), ("ground", Some(state), Some(2.0), Some(-3.0)));
        }
        let t = read(9, &[&place[..], &[0x20, 0x33, 25, 40, 128]].concat()).unwrap();
        assert_eq!((t.kind, t.alt_m, t.climb_ms, t.wind_deg), ("thermal", Some(800.0), Some(2.5), Some(180.0)));
        assert_eq!(read(10, &[1, 2, 3]).unwrap().kind, "other");
        // no device has these numbers, and there are no such types
        let nobody = [(0, 1), (0xFF, 1), (0xDE, 0), (0xDE, 0xFFFF)];
        assert!(nobody.iter().all(|&(maker, id)| fanet(&fanet_payload(maker, id, 2, b"x")).is_none()));
        assert!((11..64).all(|kind| read(kind, &[1; 20]).is_none()));
        // cut short anywhere, and with anything in it
        let whole = fanet_payload(0xDE, 7, 1, &fanet_tracking(1, 1.0, 1.0, 100.0, 1.0, 1.0, 1.0));
        assert!((0..whole.len()).all(|n| fanet(&whole[..n]).is_none()));
        let mut s = 7u64;
        for i in 0..20_000 {
            let mut next = || {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (s >> 40) as u8
            };
            fanet(&(0..i % 40).map(|_| next()).collect::<Vec<u8>>());
        }
    }

    #[test]
    fn other_private_lora_is_not_meshcore() {
        assert_eq!(meshcore(&[]), None);
        assert_eq!(meshcore(b"T=21.5;H=48;B=3.91"), None);
        // a message whose cipher blocks do not add up, another version, a path longer than any
        assert_eq!(meshcore(&[&[2 << 2 | 1, 0][..], &[0x77; 21]].concat()), None);
        assert_eq!(meshcore(&[&[0x40 | 3 << 2 | 1, 0][..], &[1; 4]].concat()), None);
        assert_eq!(meshcore(&[&[2 << 2 | 1, 2 << 6 | 30][..], &[1; 110]].concat()), None);
        // Meshtastic's packets with somebody's private sync word
        assert_eq!(meshcore(&mesh_packet(0xa1b2c3d4, 7, 3, "LongFast", 67, &battery_payload(87, 4.02))), None);
        // random packets of every length: next to none pass
        let mut s = 5u64;
        let mut byte = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 40) as u8
        };
        let passed = (0..20_000).filter(|i| meshcore(&(0..5 + i % 80).map(|_| byte()).collect::<Vec<u8>>()).is_some()).count();
        assert!(passed < 300, "{passed}");
    }

    #[test]
    fn lora_aprs_stations() {
        let p = lora_aprs(&aprs_payload("N0CALL-7>APLRT1,WIDE1-1:!0000.00N/00000.00E>Tracker, bat 4.05 V")).expect("tracker");
        assert_eq!((p.call.as_str(), p.kind, p.lat.zip(p.lon), p.device, p.hops), ("N0CALL-7", "position", Some((0.0, 0.0)), Some("tracker"), 0));
        let far = lora_aprs(&aprs_payload("N0CALL-7>APLRT1:!1030.00N/02015.00W>/A=001000")).expect("tracker");
        assert_eq!((far.lat, far.lon, far.altitude_m.map(f64::round)), (Some(10.5), Some(-20.25), Some(305.0)));
        // an object stands where it stands, not where who reports it does
        let club = lora_aprs(&aprs_payload("N0CALL>APRS:;DEMO     *010000z1030.00N/02015.00W-a club")).expect("object");
        assert_eq!((club.kind, club.lat, club.ambiguity_m), ("object", None, None));
        assert_eq!((p.symbol.as_deref(), p.comment.as_str()), (Some("/>"), "Tracker, bat 4.05 V"));
        // weather, relayed by a gateway
        let p = lora_aprs(&aprs_payload("N0CALL-13>APLRG1,N0CALL-10*:!0000.00N/00000.00E_090/005g012t041h85b10132")).expect("weather");
        assert_eq!((p.hops, p.device, p.weather.and_then(|w| w.temp_c).map(f64::round)), (1, Some("gateway"), Some(5.0)));
        // a bulletin is for everybody; what stations write to each other is not passed on
        let p = lora_aprs(&aprs_payload("N0CALL>APRS::BLN1     :net at 20:00")).expect("bulletin");
        assert_eq!((p.kind, p.comment.as_str()), ("message", "net at 20:00"));
        // what a gateway passes on is its sender's
        let p = lora_aprs(&aprs_payload("N0CALL-10>APLRG1:}N0CALL-7>APLRT1:!1030.00N/02015.00W>")).expect("third party");
        assert_eq!((p.call.as_str(), p.lat), ("N0CALL-7", Some(10.5)));
        let p = lora_aprs(&aprs_payload("N0CALL>APRS::N0CALL-9 :hello{1")).expect("message");
        assert_eq!((p.kind, p.comment.as_str()), ("message", ""));
        assert_eq!(lora_aprs(b"N0CALL>APRS:>no mark"), None);
        assert_eq!(lora_aprs(&aprs_payload("T=21.5;H=48>1:2")), None);
    }

    #[test]
    fn aes_matches_fips_197() {
        // FIPS-197 appendix C.1
        let key: [u8; 16] = unhex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let mut b: [u8; 16] = unhex("00112233445566778899aabbccddeeff").try_into().unwrap();
        Aes128::new(&key).encrypt(&mut b);
        assert_eq!(b.to_vec(), unhex("69c4e0d86a7b0430d8cdb78070b4c55a"));
        Aes128::new(&key).decrypt(&mut b);
        assert_eq!(b.to_vec(), unhex("00112233445566778899aabbccddeeff"));
    }

    #[test]
    fn aes_ctr_matches_sp800_38a() {
        // NIST SP 800-38A F.5.1, first two blocks (a full 128-bit counter, but no carry out of the last byte here)
        let key: [u8; 16] = unhex("2b7e151628aed2a6abf7158809cf4f3c").try_into().unwrap();
        let iv: [u8; 16] = unhex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff").try_into().unwrap();
        let mut d = unhex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
        // the counter's last four bytes start at 0xfcfdfeff: one step is 0xfcfdff00, as with a full counter
        aes_ctr(&key, &iv, &mut d);
        assert_eq!(d, unhex("874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff"));
    }

    #[test]
    fn long_fast_hash_is_8() {
        assert_eq!(channel_hash("LongFast", &DEFAULT_KEY), 8);
    }

    #[test]
    fn node_info_round_trips() {
        let p = mesh_packet(0xa1b2c3d4, 0x1234_5678, 3, "LongFast", 4, &user_payload(0xa1b2c3d4, "Balcony node", "BALC", 43));
        let m = meshtastic(&p, true).unwrap();
        assert_eq!((m.from.as_str(), m.broadcast, m.hop_start, m.preset), ("!a1b2c3d4", true, 3, Some("LongFast")));
        let u = m.user.unwrap();
        assert_eq!((u.long_name.as_deref(), u.short_name.as_deref(), u.hw_model), (Some("Balcony node"), Some("BALC"), Some(43)));
    }

    #[test]
    fn battery_round_trips() {
        let p = mesh_packet(0x0badcafe, 7, 3, "LongFast", 67, &battery_payload(87, 4.05));
        let m = meshtastic(&p, true).unwrap();
        assert_eq!((m.port, m.battery), (Some(67), Some(87)));
        assert!((m.voltage.unwrap() - 4.05).abs() < 1e-6);
    }

    #[test]
    fn texts_and_places_of_the_public_channel() {
        let read = |port: u32, payload: &[u8]| meshtastic(&mesh_packet(0x0badcafe, 7, 3, "LongFast", port, payload), true).unwrap();
        assert_eq!(read(1, "Cześć,\nhello all".as_bytes()).text.as_deref(), Some("Cześć, hello all"));
        assert_eq!(read(1, &[0xFF, 0xFE]).text, None);
        // the whole position, and one rounded to 13 bits, as the app has it on the public channel
        let m = read(3, &position_payload(10.25, -20.5, -12, 32));
        assert_eq!((m.lat, m.lon, m.altitude_m, m.precision_m), (Some(10.25), Some(-20.5), Some(-12), None));
        let m = read(3, &position_payload(10.25, -20.5, 300, 13));
        let off = ((m.lat.unwrap() - 10.25).abs() * 111_320.0, (m.lon.unwrap() + 20.5).abs() * 111_320.0);
        let p = m.precision_m.unwrap();
        assert!((2900.0..2930.0).contains(&p) && off.0 <= p && off.1 <= p, "{off:?} {p}");
        assert_eq!(read(3, &position_payload(0.0, 0.0, 0, 32)).lat, None);
        // the same to one node only: it was sent, not what
        let one = |port: u32, payload: &[u8]| {
            let mut p = mesh_packet(0x0badcafe, 7, 3, "LongFast", port, payload);
            p[..4].copy_from_slice(&0xa1b2_c3d4u32.to_le_bytes());
            meshtastic(&p, true).unwrap()
        };
        assert_eq!((one(1, b"hello").port, one(1, b"hello").text), (Some(1), None));
        assert_eq!(one(3, &position_payload(10.25, -20.5, 0, 32)).lat, None);
    }

    #[test]
    fn private_channel_gives_its_header_only() {
        let mut p = mesh_packet(0x0badcafe, 7, 3, "LongFast", 1, b"hello");
        p[13] ^= 0x55; // another channel's hash
        assert!(meshtastic(&p, true).is_none());
        let m = meshtastic(&p, false).unwrap();
        assert!(!m.decrypted && m.port.is_none());
    }

    #[test]
    fn lorawan_frames() {
        // unconfirmed uplink from 260B1234 (a TTN address), FCnt 513, FPort 2, 3 payload bytes, MIC
        let up = [0x40, 0x34, 0x12, 0x0b, 0x26, 0x80, 0x01, 0x02, 0x02, 0xaa, 0xbb, 0xcc, 1, 2, 3, 4];
        let f = lorawan(&up, false).unwrap();
        assert_eq!((f.mtype, f.dev_addr.as_deref(), f.fcnt, f.port, f.network, f.adr), ("data_up", Some("260B1234"), Some(513), Some(2), Some("ttn"), true));
        // the same bytes cannot be a downlink
        assert!(lorawan(&up, true).is_none());
        let mut join = vec![0x00];
        join.extend((1..=8).rev());
        join.extend((0x11..=0x18).rev());
        join.extend([0x34, 0x12, 1, 2, 3, 4]);
        let j = lorawan(&join, false).unwrap();
        assert_eq!((j.mtype, j.join_eui.as_deref(), j.dev_eui.as_deref()), ("join_request", Some("0102030405060708"), Some("1112131415161718")));
    }
}
