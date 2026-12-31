//! Vehicles and roadside units that talk on 5.9 GHz: ITS-G5 (ETSI, Europe and much of the world) and DSRC (WAVE,
//! North America), both IEEE 802.11p, which is 802.11a's OFDM at half the clock in 10 MHz channels. wifi_ofdm.rs
//! reads the packets at 10 MS/s as it reads Wi-Fi at 20 (the FCS decides); this module reads what is in them. Each is
//! a broadcast data frame with no access point, LLC/SNAP, then either GeoNetworking (EtherType 0x8947) or WSMP
//! (0x88DC), usually wrapped in an IEEE 1609.2 signature, which signs the message but leaves it readable. Under
//! GeoNetworking comes BTP and the message with ETSI's ITS PDU header (ASN.1 unaligned PER): a vehicle's CAM says what
//! kind of station it is (car, bus, tram, truck...), a DENM what it warns of, a traffic light's SPaT its phases. Under
//! WSMP comes an SAE J2735 message frame (BSM, SPaT, MAP...). Both say where a vehicle is and how it moves, for every
//! other vehicle to hear; a station's latest place is given out. The pseudonyms that keep vehicles apart, their MAC
//! address and station ID, are not, so that nobody's way can be put together from one capture to the next.
//!
//! C-V2X carries the same messages over LTE's sidelink, and in China a set of its own (T/CSAE 53) under a network
//! header of its own (DSMP). cv2x.rs reads that radio and hands the messages over to this module.

use std::collections::BTreeMap;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;

/// The rate the packets are read at: 10 MHz channels.
pub const FS: f64 = 10e6;

/// Where a station says it is, degrees, and how it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Place {
    pub lat: f64,
    pub lon: f64,
    pub speed_kmh: Option<f64>,
    /// Degrees from north.
    pub heading: Option<f64>,
}

impl Place {
    /// None off the globe, or at 0, 0, which is a receiver without a fix.
    fn new(lat: f64, lon: f64, speed_ms: Option<f64>, heading: Option<f64>) -> Option<Self> {
        // nothing on a road does more than 400 km/h
        let speed_kmh = speed_ms.map(|v| v * 3.6).filter(|v| (0.0..400.0).contains(v));
        let heading = heading.filter(|h| (0.0..360.0).contains(h));
        (lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat, lon) != (0.0, 0.0)).then_some(Self { lat, lon, speed_kmh, heading })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Station {
    /// ETSI's station type: 1 pedestrian, 2 cyclist, 3 moped, 4 motorcycle, 5 passenger car, 6 bus, 7 light truck,
    /// 8 heavy truck, 9 trailer, 10 special vehicle, 11 tram, 15 roadside unit; 0 unknown (and the vehicles of J2735
    /// and of China, whose messages say it farther on than they are read here).
    pub kind: u8,
    /// Its messages: "cam", "denm", "spat", "map", "ivi", "bsm"...
    pub messages: Vec<&'static str>,
    pub packets: u32,
    /// Its packets carried an IEEE 1609.2 signature.
    pub signed: bool,
    /// Its latest.
    pub place: Option<Place>,
}

/// A DENM's event: ETSI's cause code and sub-cause (3 roadworks, 94 stationary vehicle, 95 emergency vehicle...).
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Warning {
    pub cause: u8,
    pub sub: u8,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Over 802.11p, "ITS-G5" (GeoNetworking) or "DSRC" (WSMP), the one more packets came in. "C-V2X" over LTE's
    /// sidelink, whatever it carries.
    pub standard: &'static str,
    pub packets: u32,
    pub stations: Vec<Station>,
    pub warnings: Vec<Warning>,
    /// The channel (5 MHz numbering: 180 at 5.9 GHz).
    pub channel: u16,
    pub seconds: f32,
    #[serde(skip)]
    pub constellation: Option<crate::constellation::Constellation>,
}

/// A message of ETSI's ITS stack (by its message ID) or of SAE J2735 (by its DSRC message ID).
fn etsi_message(id: u8) -> Option<&'static str> {
    Some(match id {
        1 => "denm",
        2 => "cam",
        3 => "poi",
        4 => "spat",
        5 => "map",
        6 => "ivi",
        7 => "ev_rsr",
        8 => "tistpg",
        9 => "srem",
        10 => "ssem",
        11 => "evcsn",
        12 => "saem",
        13 => "rtcm",
        14 => "cpm",
        16 => "vam",
        _ => return None,
    })
}

fn j2735_message(id: u16) -> Option<&'static str> {
    Some(match id {
        18 => "map",
        19 => "spat",
        20 => "bsm",
        22 => "eva",
        27 => "rsa",
        28 => "rtcm",
        29 => "srem",
        30 => "ssem",
        31 => "tim",
        32 => "psm",
        _ => return None,
    })
}

/// The messages of China's vehicles and roadside units (T/CSAE 53-2020), by their place in its MessageFrame.
const CSAE_MESSAGES: [&str; 5] = ["bsm", "map", "rsm", "spat", "rsi"];

/// Messages only roadside units send.
fn from_roadside(m: &str) -> bool {
    matches!(m, "spat" | "map" | "ivi" | "tim" | "rsa" | "ssem" | "saem" | "rsm" | "rsi")
}

/// Whose network header and messages a packet has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stack {
    /// GeoNetworking and ETSI's messages.
    Etsi,
    /// WSMP and SAE J2735.
    Wave,
    /// DSMP and T/CSAE 53.
    China,
}

/// Bits of an unaligned PER encoding, most significant first.
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: usize) -> Option<u64> {
        let mut v = 0u64;
        for _ in 0..n {
            let byte = *self.b.get(self.at / 8)?;
            v = v << 1 | ((byte >> (7 - self.at % 8)) & 1) as u64;
            self.at += 1;
        }
        Some(v)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.at += n;
        (self.at <= 8 * self.b.len()).then_some(())
    }
}

/// An OER octet string: its length, then the bytes.
fn opaque(b: &[u8]) -> Option<&[u8]> {
    let first = *b.first()?;
    let (len, at) = if first < 0x80 {
        (first as usize, 1)
    } else {
        let n = (first & 0x7F) as usize;
        if n == 0 || n > 3 {
            return None;
        }
        let mut l = 0usize;
        for i in 0..n {
            l = l << 8 | *b.get(1 + i)? as usize;
        }
        (l, 1 + n)
    };
    b.get(at..at + len)
}

/// What an IEEE 1609.2 structure (version 3, OER) carries: unsecured data, or the data a signature covers; and whether
/// it was signed. Encrypted data is not read.
fn unwrap_1609(b: &[u8]) -> Option<(&[u8], bool)> {
    if *b.first()? != 3 {
        return None;
    }
    match *b.get(1)? {
        0x80 => opaque(b.get(2..)?).map(|p| (p, false)),
        0x81 => {
            // hashId, then the payload's preamble: the data itself is there, not only its hash
            if b.get(3)? & 0x40 == 0 {
                return None;
            }
            unwrap_1609(b.get(4..)?).map(|(p, _)| (p, true))
        }
        _ => None,
    }
}

/// One packet's sender and message.
pub(crate) struct Packet {
    /// The sender's station type from the network header, if it has one.
    kind: Option<u8>,
    message: &'static str,
    /// The station type the message itself gives (a CAM's or a DENM's).
    said_kind: Option<u8>,
    warning: Option<Warning>,
    place: Option<Place>,
    signed: bool,
    stack: Stack,
}

/// GeoNetworking: basic header, perhaps the 1609.2 wrapper, common header, the extended header its type calls for
/// (with the sender's address and station type), BTP, then the message.
fn geonetworking(b: &[u8]) -> Option<Packet> {
    let version = b.first()? >> 4;
    let (rest, signed) = match b[0] & 0x0F {
        1 => (b.get(4..)?, false),
        2 => unwrap_1609(b.get(4..)?)?,
        _ => return None,
    };
    let c = rest.get(..8)?;
    let next = c[0] >> 4;
    let (ext_len, pv_at) = match (c[1] >> 4, c[1] & 0x0F) {
        // beacon: the sender's position vector only
        (1, _) => (24, 0),
        // geo-unicast; geo-anycast and geo-broadcast; single-hop and multi-hop broadcast; location service
        (2, _) => (48, 4),
        (3, _) | (4, _) => (44, 4),
        (5, 0) => (28, 0),
        (5, 1) => (28, 4),
        (6, 0) => (36, 4),
        (6, 1) => (48, 4),
        _ => return None,
    };
    let ext = rest.get(8..8 + ext_len)?;
    // the address: M, the station type (5 bits; 4 before version 1), ...
    let st = if version >= 1 { (ext[pv_at] >> 2) & 0x1F } else { (ext[pv_at] >> 3) & 0x0F };
    let kind = (st <= 15).then_some(st);
    let place = position_vector(&ext[pv_at..]);
    let after = rest.get(8 + ext_len..)?;
    // BTP-A or BTP-B: the ports, 4 bytes
    let msg = match next {
        1 | 2 => after.get(4..)?,
        _ => return None,
    };
    let (version, id) = (*msg.first()?, *msg.get(1)?);
    if !(1..=3).contains(&version) {
        return None;
    }
    let message = etsi_message(id)?;
    let mut bits = Bits { b: msg, at: 48 };
    let (said_kind, warning) = match message {
        "cam" => (cam_station(&mut bits), None),
        "denm" => denm(&mut bits).map_or((None, None), |(k, w)| (Some(k), w)),
        _ => (None, None),
    };
    Some(Packet { kind, message, said_kind, warning, place, signed, stack: Stack::Etsi })
}

/// The sender's long position vector: its address and a time, then latitude and longitude in tenths of a millionth
/// of a degree, a bit for a good position, the speed in cm/s (15 bits, signed) and the heading in tenths of a degree.
fn position_vector(b: &[u8]) -> Option<Place> {
    let i32be = |at: usize| Some(i32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as f64 / 1e7);
    let u16be = |at: usize| Some(u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]));
    let speed = ((u16be(20)? << 1) as i16 >> 1) as f64 / 100.0;
    // backwards is a speed too
    Place::new(i32be(12)?, i32be(16)?, Some(speed.abs()), Some(u16be(22)? as f64 / 10.0))
}

/// A BSM's core data, behind its length and three bits of what follows it: count, temporary ID and second, then where
/// the vehicle is (its height and accuracy left out) and how it moves.
fn bsm(b: &mut Bits) -> Option<Place> {
    if b.read(1)? == 1 {
        b.skip(15)?;
    } else {
        b.skip(7)?;
    }
    b.skip(3 + 7 + 32 + 16)?;
    let lat = b.read(31)? as f64 / 1e7 - 90.0;
    let lon = (b.read(32)? as f64 - 1_799_999_999.0) / 1e7;
    b.skip(16 + 32 + 3)?;
    let (speed, heading) = (b.read(13)?, b.read(15)?);
    // the highest values say "not known"
    Place::new(lat, lon, (speed != 8191).then_some(speed as f64 * 0.02), Some(heading as f64 * 0.0125))
}

/// A CAM's station type: after the generation time, CamParameters' extension and presence bits and BasicContainer's
/// extension bit.
fn cam_station(b: &mut Bits) -> Option<u8> {
    b.skip(16 + 3 + 1)?;
    let st = b.read(8)? as u8;
    (st <= 15).then_some(st)
}

/// A DENM's sender type and event, read through its management container (with an event position that stays here).
fn denm(b: &mut Bits) -> Option<(u8, Option<Warning>)> {
    let situation = b.read(1)? == 1;
    b.skip(2)?;
    // ManagementContainer: extension, then termination, relevance distance and direction, validity, interval present
    if b.read(1)? == 1 {
        return None;
    }
    let opt: Vec<bool> = (0..5).map(|_| b.read(1).map(|v| v == 1)).collect::<Option<_>>()?;
    // action ID, detection and reference time
    b.skip(48 + 42 + 42)?;
    if opt[0] {
        b.skip(1)?;
    }
    // the event's position: latitude, longitude, confidence ellipse, altitude
    b.skip(31 + 32 + 36 + 24)?;
    for (present, n) in opt[1..].iter().zip([3, 2, 17, 14]) {
        if *present {
            b.skip(n)?;
        }
    }
    let kind = b.read(8)? as u8;
    if !situation {
        return Some((kind, None));
    }
    // SituationContainer: extension, linked cause and history present, information quality, then the cause code
    b.skip(1 + 2 + 3 + 1)?;
    let cause = b.read(8)? as u8;
    let sub = b.read(8)? as u8;
    Some((kind, (cause > 0).then_some(Warning { cause, sub })))
}

/// WSMP (IEEE 1609.3): its headers, then a J2735 message frame, as a rule inside 1609.2.
fn wsmp(b: &[u8]) -> Option<Packet> {
    let h = *b.first()?;
    if h & 0x07 != 3 {
        return None;
    }
    let mut at = 1;
    if h & 0x08 != 0 {
        let n = *b.get(at)? as usize;
        at += 1;
        for _ in 0..n {
            let len = *b.get(at + 1)? as usize;
            at += 2 + len;
        }
    }
    // only the PSID, no extensions
    if *b.get(at)? != 0 {
        return None;
    }
    at += 1;
    let first = *b.get(at)?;
    at += match first {
        0x00..=0x7F => 1,
        0x80..=0xBF => 2,
        0xC0..=0xDF => 3,
        _ => 4,
    };
    let l0 = *b.get(at)?;
    let (len, n) = if l0 < 0x80 { (l0 as usize, 1) } else { ((((l0 & 0x3F) as usize) << 8) | *b.get(at + 1)? as usize, 2) };
    at += n;
    let wsm = b.get(at..at + len)?;
    let (frame, signed) = unwrap_1609(wsm).unwrap_or((wsm, false));
    // MessageFrame: extension bit, then the message ID (0..32767)
    let mut bits = Bits { b: frame, at: 0 };
    bits.skip(1)?;
    let message = j2735_message(bits.read(15)? as u16)?;
    let place = if message == "bsm" { bsm(&mut bits) } else { None };
    Some(Packet { kind: None, message, said_kind: None, warning: None, place, signed, stack: Stack::Wave })
}

/// DSMP (YD/T 3707): version and extension, the application's number, a length, then a message frame of T/CSAE 53, as
/// a rule inside China's copy of the 1609.2 wrapper.
fn dsmp(b: &[u8]) -> Option<Packet> {
    // version 0 without extensions
    if b.first()? & 0xF0 != 0 {
        return None;
    }
    let at = if b.get(1)? & 0x80 == 0 { 2 } else { 3 };
    let len = u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]) as usize;
    let data = b.get(at + 2..at + 2 + len)?;
    let (frame, signed) = unwrap_1609(data).unwrap_or((data, false));
    // MessageFrame: extension bit, then which of the messages it is
    let mut bits = Bits { b: frame, at: 0 };
    if bits.read(1)? == 1 {
        return None;
    }
    let message = *CSAE_MESSAGES.get(bits.read(3)? as usize)?;
    let place = if message == "bsm" { csae_bsm(&mut bits) } else { None };
    Some(Packet { kind: None, message, said_kind: None, warning: None, place, signed, stack: Stack::China })
}

/// The start of a Chinese BSM: like SAE's, but the ID has eight bytes, and most of what is not the place is optional.
fn csae_bsm(b: &mut Bits) -> Option<Place> {
    b.skip(1)?;
    let opt: Vec<bool> = (0..7).map(|_| b.read(1).map(|v| v == 1)).collect::<Option<_>>()?;
    // count, ID, second and how sure that is
    b.skip(7 + 64 + 16 + if opt[0] { 6 } else { 0 })?;
    let height = b.read(1)? == 1;
    let lat = b.read(31)? as f64 / 1e7 - 90.0;
    let lon = (b.read(32)? as f64 - 1_799_999_999.0) / 1e7;
    b.skip(if height { 16 } else { 0 } + if opt[1] { 32 } else { 0 })?;
    if opt[2] {
        // how sure the place is, and perhaps the height
        let and_height = b.read(1)? == 1;
        b.skip(if and_height { 8 } else { 4 })?;
    }
    // the gear
    b.skip(3)?;
    let (speed, heading) = (b.read(13)?, b.read(15)?);
    Place::new(lat, lon, (speed != 8191).then_some(speed as f64 * 0.02), Some(heading as f64 * 0.0125))
}

/// What C-V2X carries as its "non-IP" kind of data: an octet for the family of messages (TS 24.386, 7.1), then the
/// network header and message of that family.
pub(crate) fn non_ip(b: &[u8]) -> Option<Packet> {
    match b.first()? {
        1 => wsmp(&b[1..]),
        3 => geonetworking(&b[1..]),
        4 => dsmp(&b[1..]),
        _ => None,
    }
}

/// The sender's MAC address (a pseudonym that changes) and the packet, from an 802.11 frame with its FCS.
fn packet(frame: &[u8]) -> Option<([u8; 6], Packet)> {
    // data or QoS data, to no distribution system
    let header = match frame.first()? {
        0x08 => 24,
        0x88 => 26,
        _ => return None,
    };
    if frame.get(1)? & 0x03 != 0 || frame.len() < header + 12 {
        return None;
    }
    let body = &frame[header..frame.len() - 4];
    if body[..6] != [0xAA, 0xAA, 0x03, 0, 0, 0] {
        return None;
    }
    let src: [u8; 6] = frame[10..16].try_into().ok()?;
    let p = match u16::from_be_bytes([body[6], body[7]]) {
        0x8947 => geonetworking(&body[8..])?,
        0x88DC => wsmp(&body[8..])?,
        _ => return None,
    };
    Some((src, p))
}

/// The ITS channel of a frequency (5 MHz numbering from 5 GHz).
pub fn channel_of(hz: f64) -> u16 {
    ((hz - 5000e6) / 5e6).round().clamp(0.0, 255.0) as u16
}

/// Vehicles and roadside units in a capture at 10 MS/s (or 20, narrowed to the channel), the channel `offset_hz` from
/// the centre `center_hz`.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64, offset_hz: f64) -> Option<Report> {
    let (x, rate) = if (fs - FS).abs() < 1.0 {
        let mut x = iq.to_vec();
        if offset_hz != 0.0 {
            Mixer::new(offset_hz, fs).process(&mut x);
        }
        (x, fs)
    } else if (fs - 2.0 * FS).abs() < 1.0 {
        let mut y = iq.to_vec();
        Mixer::new(offset_hz, fs).process(&mut y);
        let mut d = ComplexDecimator::new(lowpass(31, 4.6e6, fs), 2);
        let mut out = Vec::with_capacity(y.len() / 2);
        d.process(&y, &mut out);
        (out, FS)
    } else {
        return None;
    };
    let (frames, _, points) = crate::wifi_ofdm::decode_with_points(&x, rate, 0.0);
    let mut heard = Heard::default();
    for f in &frames {
        let Some((src, p)) = packet(&f.bytes) else { continue };
        heard.add(src.iter().fold(0, |a, &b| a << 8 | b as u64), Some(p));
    }
    let (etsi, wave) = (heard.packets(Stack::Etsi), heard.packets(Stack::Wave));
    if etsi + wave == 0 {
        return None;
    }
    let (stations, warnings) = heard.said();
    Some(Report {
        standard: if wave > etsi { "DSRC" } else { "ITS-G5" },
        packets: etsi + wave,
        stations,
        warnings,
        channel: channel_of(center_hz + offset_hz),
        seconds: (iq.len() as f64 / fs) as f32,
        constellation: points.constellation(),
    })
}

/// The packets of a capture put together by sender. The senders' addresses stay here.
#[derive(Default)]
pub(crate) struct Heard {
    by: BTreeMap<u64, Sender>,
    warnings: Vec<Warning>,
}

#[derive(Default)]
struct Sender {
    kind: Option<u8>,
    messages: Vec<&'static str>,
    /// By `Stack`, and those nobody without a key can read.
    packets: [u32; 3],
    unread: u32,
    signed: bool,
    place: Option<Place>,
}

impl Heard {
    /// A packet `from` a sender, or none when what it says could not be read.
    pub(crate) fn add(&mut self, from: u64, p: Option<Packet>) {
        let e = self.by.entry(from).or_default();
        let Some(p) = p else {
            e.unread += 1;
            return;
        };
        // what the message says of its sender wins over the network header; a traffic light's messages say enough
        let roadside = from_roadside(p.message).then_some(15);
        e.kind = p.said_kind.or(e.kind).or(p.kind).or(roadside);
        if !e.messages.contains(&p.message) {
            e.messages.push(p.message);
        }
        e.packets[p.stack as usize] += 1;
        e.signed |= p.signed;
        e.place = p.place.or(e.place);
        if let Some(w) = p.warning {
            if !self.warnings.contains(&w) {
                self.warnings.push(w);
            }
        }
    }

    pub(crate) fn packets(&self, stack: Stack) -> u32 {
        self.by.values().map(|s| s.packets[stack as usize]).sum()
    }

    pub(crate) fn said(mut self) -> (Vec<Station>, Vec<Warning>) {
        self.warnings.sort();
        let one = |s: Sender| Station { kind: s.kind.unwrap_or(0), messages: s.messages, packets: s.packets.iter().sum::<u32>() + s.unread, signed: s.signed, place: s.place };
        let mut stations: Vec<Station> = self.by.into_values().map(one).collect();
        stations.sort_by_key(|s| (s.kind, std::cmp::Reverse(s.packets)));
        (stations, self.warnings)
    }
}

// ---------- synthetic stations (tests and the demo) ----------

/// A station for the tests and the demo.
#[derive(Clone, Debug)]
pub struct SynthStation {
    pub kind: u8,
    pub mac: [u8; 6],
    /// The IDs of the messages it sends: ETSI's (2 CAM, 1 DENM, 4 SPaT, 5 MAP), J2735's (20 BSM, 19 SPaT) or China's (0
    /// BSM, 1 MAP, 3 SPaT, 4 RSI).
    pub messages: Vec<u8>,
    /// Between two of its packets, s.
    pub period_s: f64,
    pub phase_s: f64,
    pub signed: bool,
    pub stack: Stack,
    /// A DENM's cause and sub-cause.
    pub cause: (u8, u8),
    pub place: Place,
    pub level: f32,
}

/// Bits written most significant first.
struct Writer(Vec<u8>, usize);

impl Writer {
    fn put(&mut self, v: u64, n: usize) {
        for k in (0..n).rev() {
            if self.1 % 8 == 0 {
                self.0.push(0);
            }
            let bit = ((v >> k) & 1) as u8;
            *self.0.last_mut().unwrap() |= bit << (7 - self.1 % 8);
            self.1 += 1;
        }
    }
}

/// The message as ASN.1 unaligned PER: the ITS PDU header and the fields the reader needs, the rest made up.
fn its_message(st: &SynthStation, id: u8, seq: u16) -> Vec<u8> {
    let mut w = Writer(Vec::new(), 0);
    w.put(2, 8);
    w.put(id as u64, 8);
    w.put(0x1000_0000 | u32::from_be_bytes([0, st.mac[3], st.mac[4], st.mac[5]]) as u64, 32);
    match id {
        2 => {
            // generation time, extension and presence (low frequency container), BasicContainer's extension, type
            w.put(seq as u64 * 100, 16);
            w.put(0b010, 3);
            w.put(0, 1);
            w.put(st.kind as u64, 8);
            // a position and a high frequency container of some sort
            w.put(0x1234_5678_9ABC_DEF0 & ((1 << 60) - 1), 60);
            w.put(0x0F0F_0F0F_0F0F, 48);
        }
        1 => {
            // situation present; management: no extension, no optional fields
            w.put(0b100, 3);
            w.put(0, 1);
            w.put(0, 5);
            w.put(0x2000_0000_0000 | seq as u64, 48);
            w.put(0x0123_4567_89A, 42);
            w.put(0x0123_4567_89B, 42);
            w.put(0x5555_5555_5555_5555 & ((1 << 63) - 1), 63);
            w.put(0x0AAA_AAAA_AAAA_AAAA & ((1 << 60) - 1), 60);
            w.put(st.kind as u64, 8);
            // situation: no extension, no linked cause or history, quality 3, the cause
            w.put(0, 3);
            w.put(3, 3);
            w.put(0, 1);
            w.put(st.cause.0 as u64, 8);
            w.put(st.cause.1 as u64, 8);
        }
        _ => {
            w.put(0xC3C3_C3C3_C3C3_C3C3, 64);
            w.put(0x5A5A_5A5A, 32);
        }
    }
    let mut b = w.0;
    // the rest of a message: lanes, phases, containers
    b.extend((0..40).map(|k| (k as u8).wrapping_mul(37) ^ id));
    b
}

/// An IEEE 1609.2 signed structure around `payload`, with a signer's digest and a signature of the right size.
fn signed(payload: &[u8]) -> Vec<u8> {
    let mut b = vec![3, 0x81, 0x00, 0x40, 3, 0x80];
    if payload.len() < 128 {
        b.push(payload.len() as u8);
    } else {
        b.extend([0x82, (payload.len() >> 8) as u8, payload.len() as u8]);
    }
    b.extend_from_slice(payload);
    // header info (PSID, generation time), signer digest, ECDSA P-256 signature
    b.extend([0x40, 0x01, 0x24, 0x00, 0x00, 0x02, 0x7B, 0x3E, 0x1C, 0x55, 0x90, 0x80]);
    b.extend([0x9D, 0x2C, 0x11, 0x47, 0x8E, 0x03, 0x6A, 0xF2]);
    b.extend([0x80, 0x80]);
    b.extend((0..64).map(|k| (k as u8).wrapping_mul(91).wrapping_add(7)));
    b
}

/// A vehicle's core data as J2735 and T/CSAE 53 both write it: the place, height, accuracy, gear and motion.
fn core(w: &mut Writer, p: &Place) {
    w.put(((p.lat + 90.0) * 1e7).round() as u64, 31);
    w.put((p.lon * 1e7 + 1_799_999_999.0).round() as u64, 32);
    w.put(5000, 16);
    w.put(0x1414_FFFF, 32);
    w.put(2, 3);
    w.put(p.speed_kmh.map_or(8191, |v| (v / 3.6 / 0.02).round() as u64), 13);
    w.put(p.heading.map_or(28_800, |v| (v / 0.0125).round() as u64), 15);
}

/// One message with its network header: what follows the EtherType on 802.11p, and the family's octet on C-V2X.
pub(crate) fn network_packet(st: &SynthStation, id: u8, seq: u16) -> Vec<u8> {
    let mut w = Writer(Vec::new(), 0);
    let wrapped = |j: Vec<u8>| if st.signed { signed(&j) } else { [vec![3, 0x80, j.len() as u8], j].concat() };
    let mut f = Vec::new();
    match st.stack {
        Stack::Wave => {
            // J2735: extension bit, message ID, then the message
            w.put(0, 1);
            w.put(id as u64, 15);
            if id == 20 {
                // the length, nothing beside the core data; count, ID, second; the core
                w.put(56, 8);
                w.put(0, 3);
                w.put(seq as u64 % 128, 7);
                w.put(0x1234_5678, 32);
                w.put(30_000, 16);
                core(&mut w, &st.place);
            } else {
                w.put(0x7F00_1234_5678_9ABC, 64);
            }
            let mut j = w.0;
            j.extend((0..30).map(|k| (k as u8).wrapping_mul(13)));
            let wsm = wrapped(j);
            f.extend([0x03, 0x00, 0x20]);
            // the length, count-encoded
            if wsm.len() < 128 {
                f.push(wsm.len() as u8);
            } else {
                f.extend([0x80 | (wsm.len() >> 8) as u8, wsm.len() as u8]);
            }
            f.extend(wsm);
        }
        Stack::China => {
            w.put(0, 1);
            w.put(id as u64, 3);
            if id == 0 {
                // no extension; only the accuracy of the place of what is optional; count, ID, second; a height
                w.put(0, 1);
                w.put(0b010_0000, 7);
                w.put(seq as u64 % 128, 7);
                w.put(0x3132_3334_3536_3738, 64);
                w.put(30_000, 16);
                w.put(1, 1);
                core(&mut w, &st.place);
            } else {
                w.put(0x7F00_1234_5678_9ABC, 64);
            }
            let mut j = w.0;
            j.extend((0..30).map(|k| (k as u8).wrapping_mul(13)));
            let data = wrapped(j);
            f.extend([0x00, 0x6F]);
            f.extend((data.len() as u16).to_be_bytes());
            f.extend(data);
        }
        Stack::Etsi => {
            let msg = its_message(st, id, seq);
            // common header: BTP-B; single-hop broadcast (or geo-broadcast for a DENM)
            let gbc = id == 1;
            let mut ch = vec![0x20, if gbc { 0x40 } else { 0x50 }, 0x02, 0x00];
            let pl = (msg.len() + 4) as u16;
            ch.extend(pl.to_be_bytes());
            ch.extend([0x01, 0x00]);
            // the extended header: (sequence number,) the sender's position vector, (the area,) media data
            let mut ext = Vec::new();
            if gbc {
                ext.extend(seq.to_be_bytes());
                ext.extend([0, 0]);
            }
            ext.push(0x80 | st.kind << 2);
            ext.push(0x00);
            ext.extend(st.mac);
            ext.extend([0x11, 0x22, 0x33, 0x44]);
            ext.extend(((st.place.lat * 1e7).round() as i32).to_be_bytes());
            ext.extend(((st.place.lon * 1e7).round() as i32).to_be_bytes());
            // the position is a good one
            ext.extend((0x8000 | (st.place.speed_kmh.unwrap_or(0.0) / 3.6 * 100.0).round() as u16 & 0x7FFF).to_be_bytes());
            ext.extend(((st.place.heading.unwrap_or(0.0) * 10.0).round() as u16).to_be_bytes());
            ext.extend(if gbc { vec![0; 16] } else { vec![0; 4] });
            let port: u16 = match id {
                2 => 2001,
                1 => 2002,
                5 => 2003,
                4 => 2004,
                _ => 2010,
            };
            let mut inner = ch;
            inner.extend(ext);
            inner.extend(port.to_be_bytes());
            inner.extend([0, 0]);
            inner.extend(msg);
            if st.signed {
                f.extend([0x12, 0x00, 0x1A, 0x01]);
                f.extend(signed(&inner));
            } else {
                f.extend([0x11, 0x00, 0x1A, 0x01]);
                f.extend(inner);
            }
        }
    }
    f
}

/// One packet as the 802.11p frame (with its FCS) a station sends.
pub fn frame(st: &SynthStation, id: u8, seq: u16) -> Vec<u8> {
    let mut f = vec![0x88, 0x00, 0x00, 0x00];
    f.extend([0xFF; 6]);
    f.extend(st.mac);
    f.extend([0xFF; 6]);
    f.extend((seq << 4).to_le_bytes());
    f.extend([0x00, 0x00]);
    f.extend([0xAA, 0xAA, 0x03, 0, 0, 0]);
    f.extend(if st.stack == Stack::Wave { [0x88, 0xDC] } else { [0x89, 0x47] });
    f.extend(network_packet(st, id, seq));
    let fcs = crate::wifi::crc32(&f);
    f.extend(fcs.to_le_bytes());
    f
}

/// IQ at 10 MS/s: each station's packets in turn, `offset_hz` off the channel, in noise of `noise` per component.
pub fn synth(stations: &[SynthStation], offset_hz: f64, seconds: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let n = (FS * seconds) as usize;
    let mut st = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut rnd = move || {
        st ^= st << 13;
        st ^= st >> 7;
        st ^= st << 17;
        (st >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut x: Vec<Complex32> = (0..n)
        .map(|_| {
            let u = rnd().max(1e-12);
            let r = (-2.0 * u.ln()).sqrt() * noise as f64;
            Complex32::from_polar(r as f32, (std::f64::consts::TAU * rnd()) as f32)
        })
        .collect();
    for (i, s) in stations.iter().enumerate() {
        let mut t = s.phase_s;
        let mut k = 0usize;
        while t < seconds {
            let id = s.messages[k % s.messages.len()];
            let wave = crate::wifi_ofdm::modulate(&frame(s, id, k as u16), 12.0, (17 + 23 * (i + k)) as u8 % 127 + 1);
            let start = (t * FS) as usize;
            // each station's own oscillator, a few kHz from the others
            let w = std::f64::consts::TAU * (offset_hz + 4e3 * i as f64) / FS;
            for (j, v) in wave.iter().enumerate() {
                if let Some(o) = x.get_mut(start + j) {
                    *o += v * s.level * Complex32::from_polar(1.0, (w * (start + j) as f64) as f32);
                }
            }
            t += s.period_s;
            k += 1;
        }
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(kind: u8, mac_last: u8) -> SynthStation {
        SynthStation {
            kind,
            mac: [0x02, 0x5E, 0x10, 0x20, 0x30, mac_last],
            messages: vec![2],
            period_s: 0.1,
            phase_s: 0.013 * mac_last as f64,
            signed: true,
            stack: Stack::Etsi,
            cause: (0, 0),
            place: Place { lat: 10.5 + mac_last as f64 / 100.0, lon: -20.25, speed_kmh: Some(54.0), heading: Some(300.0) },
            level: 1.0,
        }
    }

    #[test]
    fn cars_a_bus_and_a_traffic_light_with_a_warning() {
        let light = SynthStation { kind: 15, messages: vec![4, 4, 5, 1], period_s: 0.1, signed: false, cause: (3, 4), ..car(15, 9) };
        let st = vec![car(5, 1), car(5, 2), car(6, 3), light];
        // 18 dB SNR, 90 kHz off (20 ppm at 5.9 GHz), the radio's own clock 15 ppm off
        let mut x = synth(&st, 90e3, 0.45, 0.09, 1);
        let drift = 15e-6;
        x = (0..(x.len() as f64 / (1.0 + drift)) as usize)
            .map(|k| {
                let t = k as f64 * (1.0 + drift);
                let (i, f) = (t as usize, (t - t.floor()) as f32);
                x[i] * (1.0 - f) + x.get(i + 1).copied().unwrap_or_default() * f
            })
            .collect();
        let r = report(&x, FS, 5900e6, 0.0).expect("packets");
        assert_eq!(r.standard, "ITS-G5");
        assert_eq!(r.channel, 180);
        let kinds: Vec<u8> = r.stations.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, vec![5, 5, 6, 15], "{r:?}");
        let near = |p: Option<Place>, lat: f64| {
            let p = p.expect("a place");
            assert!((p.lat - lat).abs() < 1e-6 && (p.lon + 20.25).abs() < 1e-6, "{p:?}");
            assert!((p.speed_kmh.unwrap() - 54.0).abs() < 0.1 && (p.heading.unwrap() - 300.0).abs() < 0.1, "{p:?}");
        };
        near(r.stations[2].place, 10.53);
        near(r.stations[3].place, 10.59);
        let rsu = &r.stations[3];
        assert!(rsu.messages.contains(&"spat") && rsu.messages.contains(&"map") && rsu.messages.contains(&"denm"), "{rsu:?}");
        assert!(!rsu.signed && r.stations[0].signed);
        assert_eq!(r.warnings, vec![Warning { cause: 3, sub: 4 }]);
        assert!(r.packets >= 14, "{}", r.packets);
        // 802.11p's 6 Mb/s at half the clock: QPSK
        let c = r.constellation.expect("constellation");
        assert_eq!(c.modulation, "qpsk");
        assert!((12.0..22.0).contains(&c.mer_db), "{}", c.mer_db);
    }

    #[test]
    fn dsrc_safety_messages_from_a_20_mhz_capture() {
        let st = vec![
            SynthStation { stack: Stack::Wave, messages: vec![20], ..car(0, 4) },
            SynthStation { stack: Stack::Wave, messages: vec![19, 18], signed: false, ..car(15, 5) },
        ];
        let x = synth(&st, -40e3, 0.3, 0.06, 2);
        // the same at 20 MS/s, the channel 3 MHz off the centre
        let up: Vec<Complex32> = x.iter().flat_map(|&v| [v, v]).collect();
        let mut y = up;
        // the mixer takes its frequency down to zero: up from zero, it puts the channel at -3 MHz
        Mixer::new(3e6, 2.0 * FS).process(&mut y);
        let r = report(&y, 2.0 * FS, 5863e6, -3e6).expect("packets");
        assert_eq!(r.standard, "DSRC");
        assert_eq!(r.channel, 172);
        assert_eq!(r.stations.len(), 2, "{r:?}");
        assert_eq!(r.stations[0].messages, vec!["bsm"]);
        let p = r.stations[0].place.expect("a place");
        assert!((p.lat - 10.54).abs() < 1e-6 && (p.lon + 20.25).abs() < 1e-6, "{p:?}");
        assert!((p.speed_kmh.unwrap() - 54.0).abs() < 0.1 && (p.heading.unwrap() - 300.0).abs() < 0.1, "{p:?}");
        assert_eq!(r.stations[1].place, None, "a light's messages in J2735 don't start with one");
        assert_eq!(r.stations[1].kind, 15);
        assert_eq!(r.stations[1].messages, vec!["spat", "map"]);
    }

    #[test]
    fn chinas_messages_from_their_bytes() {
        let st = SynthStation { stack: Stack::China, ..car(0, 6) };
        for signed in [true, false] {
            let st = SynthStation { signed, ..st.clone() };
            let p = non_ip(&[vec![4], network_packet(&st, 0, 9)].concat()).expect("a BSM");
            assert_eq!((p.message, p.signed, p.stack), ("bsm", signed, Stack::China));
            let at = p.place.expect("a place");
            assert!((at.lat - 10.56).abs() < 1e-6 && (at.lon + 20.25).abs() < 1e-6, "{at:?}");
            assert!((at.speed_kmh.unwrap() - 54.0).abs() < 0.1 && (at.heading.unwrap() - 300.0).abs() < 0.1, "{at:?}");
            let said: Vec<_> = [1, 2, 3, 4].map(|id| non_ip(&[vec![4], network_packet(&st, id, 9)].concat()).expect("a message")).iter().map(|p| p.message).collect();
            assert_eq!(said, ["map", "rsm", "spat", "rsi"]);
        }
        // the same with everything optional before the place and the motion there: how sure the time, place and height
        // are
        let mut w = Writer(Vec::new(), 0);
        for (v, n) in [(0, 4), (0, 1), (0b111_0000, 7), (5, 7), (77, 64), (30_000, 16), (9, 6), (1, 1)] {
            w.put(v, n);
        }
        w.put(1_005_600_000, 31);
        w.put(1_597_499_999, 32);
        for (v, n) in [(5000, 16), (0x1414_FFFF, 32), (1, 1), (0xAA, 8), (2, 3), (750, 13), (24_000, 15), (0, 40)] {
            w.put(v, n);
        }
        let p = dsmp(&[vec![0, 0x6F, 0, w.0.len() as u8], w.0].concat()).expect("a BSM").place.expect("a place");
        assert!((p.lat - 10.56).abs() < 1e-6 && (p.lon + 20.25).abs() < 1e-6 && p.heading == Some(300.0), "{p:?}");
        // a header this module doesn't know, and data cut short
        assert!(dsmp(&[0x10, 0x6F, 0, 1, 0]).is_none() && dsmp(&[0, 0x6F, 0, 9, 0]).is_none());
    }

    #[test]
    fn places_that_are_none() {
        let at = |lat: i32, lon: i32, speed: u16, heading: u16| {
            position_vector(&[&[0u8; 12][..], &lat.to_be_bytes(), &lon.to_be_bytes(), &speed.to_be_bytes(), &heading.to_be_bytes()].concat())
        };
        assert_eq!((at(0, 0, 0, 0), at(910_000_000, 10, 0, 0)), (None, None));
        // reversing at 2 m/s, which way unknown
        let p = at(105_000_000, -202_500_000, 0x8000 | (-200i16 as u16 & 0x7FFF), 3601).unwrap();
        assert_eq!((p.speed_kmh, p.heading), (Some(7.2), None));
    }

    #[test]
    fn wifi_beacons_are_not_vehicles() {
        let aps = crate::wifi::demo_aps(36);
        let cs8 = crate::wifi::synth_capture_ofdm(&aps, 20e6, 0.0, 0.0, 0.25, 3);
        let x = crate::filter::cs8_to_complex(&cs8);
        assert!(report(&x, 20e6, 5180e6, 0.0).is_none());
        // and noise is nothing
        assert!(report(&synth(&[], 0.0, 0.1, 0.1, 4), FS, 5900e6, 0.0).is_none());
    }
}
