//! Extended advertising (Bluetooth 5; Core 5.4, volume 6 part B 2.3.4): the payload that ADV_EXT_IND on the three
//! advertising channels and AUX_ADV_IND on the other 37 share, and what it brings that the older packets have no room
//! for: the announcements of public audio broadcasts (Auracast), after the Basic Audio Profile 1.0.1 and the Public
//! Broadcast Profile 1.0. Remote ID and the rest have their readers in ble.rs.
//!
//! The announcement is all that is read of a broadcast. The sound is in a stream that hops over the channels on its own
//! schedule, coded with LC3.

use serde::Serialize;

/// The radios an extended advertisement can use.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Phy {
    One,
    Two,
    /// Long range with S = 8, or S = 2.
    Coded(bool),
}

impl Phy {
    /// Its number in a pointer.
    pub fn code(self) -> u8 {
        match self {
            Phy::One => 0,
            Phy::Two => 1,
            Phy::Coded(_) => 2,
        }
    }
}

/// The extended header and what follows it.
#[derive(Debug, Default, PartialEq)]
pub struct Extended<'a> {
    pub address: Option<&'a [u8]>,
    /// Data id and set id: the packets of one advertisement have the same.
    pub adi: Option<u16>,
    pub aux: Option<Aux>,
    pub tx_power: Option<i8>,
    pub data: &'a [u8],
}

/// Where the rest of an advertisement follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aux {
    pub channel: u8,
    /// 0: 1 Mb/s, 1: 2 Mb/s, 2: long range.
    pub phy: u8,
}

/// Reads the payload of a PDU of type 7; None when its header does not fit in it.
pub fn read(payload: &[u8]) -> Option<Extended<'_>> {
    let length = (*payload.first()? & 0x3F) as usize;
    let (header, data) = payload[1..].split_at_checked(length)?;
    let mut out = Extended { data, ..Default::default() };
    let Some((&flags, mut rest)) = header.split_first() else { return Some(out) };
    let mut field = |bit: u8, n: usize| -> Option<Option<&[u8]>> {
        if flags >> bit & 1 == 0 {
            return Some(None);
        }
        let (field, after) = rest.split_at_checked(n)?;
        rest = after;
        Some(Some(field))
    };
    out.address = field(0, 6)?;
    // whom it is for, and the tone for finding directions
    field(1, 6)?;
    field(2, 1)?;
    out.adi = field(3, 2)?.map(|b| u16::from_le_bytes([b[0], b[1]]));
    out.aux = field(4, 3)?.map(|b| Aux { channel: b[0] & 0x3F, phy: b[2] >> 5 }).filter(|a| a.channel < 37 && a.phy < 3);
    // where the periodic packets are
    field(5, 18)?;
    out.tx_power = field(6, 1)?.map(|b| b[0] as i8);
    Some(out)
}

/// Whether data is whole AD structures: the end of a longer advertisement, sent in a packet of its own, rarely is.
pub fn whole(data: &[u8]) -> bool {
    let mut i = 0;
    while i < data.len() && data[i] != 0 {
        i += 1 + data[i] as usize;
    }
    i == data.len() || i < data.len() && data[i..].iter().all(|&b| b == 0)
}

/// Service data of the two announcements, and the AD type of the broadcast's name.
pub const BROADCAST: u16 = 0x1852;
pub const PUBLIC_BROADCAST: u16 = 0x1856;
pub const BROADCAST_NAME: u8 = 0x30;

/// An audio broadcast for anybody who has the headphones for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Broadcast {
    pub id: Option<u32>,
    pub name: Option<String>,
    /// Listening takes a code. None: the public announcement, which says it, was not there.
    pub encrypted: Option<bool>,
    /// Streams of the two qualities any receiver plays: 16 or 24 kHz, and 48 kHz.
    pub standard: bool,
    pub high: bool,
}

impl Broadcast {
    /// Adds what an announcement's service data says; `body` is what follows the UUID.
    pub fn announced(&mut self, uuid: u16, body: &[u8]) {
        match (uuid, body) {
            (BROADCAST, &[a, b, c, ..]) => self.id = Some(u32::from_le_bytes([a, b, c, 0])),
            (PUBLIC_BROADCAST, &[features, ..]) => {
                (self.encrypted, self.standard, self.high) = (Some(features & 1 != 0), features & 2 != 0, features & 4 != 0);
            }
            _ => {}
        }
    }

    /// A broadcast has an id; its name is for everybody only when it says that it is public.
    pub fn settled(mut self) -> Option<Self> {
        self.id?;
        self.name = self.name.filter(|_| self.encrypted.is_some());
        Some(self)
    }

    pub fn named(&mut self, text: &[u8]) {
        let text = String::from_utf8_lossy(text).trim_end_matches('\0').trim().to_string();
        if !text.is_empty() && !text.chars().any(char::is_control) {
            self.name = Some(text);
        }
    }
}

// ---------- packets to send, for tests and the demo ----------

/// A PDU of type 7 with an address, a set id, a pointer to a channel (with its radio), and data.
pub fn pdu(address: Option<[u8; 6]>, adi: u16, aux: Option<Aux>, data: &[u8]) -> Vec<u8> {
    let flags = address.is_some() as u8 | 1 << 3 | (aux.is_some() as u8) << 4;
    let mut header = vec![flags];
    header.extend(address.iter().flatten());
    header.extend(adi.to_le_bytes());
    if let Some(a) = aux {
        // 30 µs units, 20 of them later
        header.extend([a.channel, 20, a.phy << 5]);
    }
    let payload = [&[header.len() as u8], &header[..], data].concat();
    // a random address
    [&[0x47, payload.len() as u8], &payload[..]].concat()
}

/// An AD structure.
pub fn ad(kind: u8, data: &[u8]) -> Vec<u8> {
    [&[data.len() as u8 + 1, kind], data].concat()
}

/// Service data for a 16-bit UUID.
pub fn service(uuid: u16, data: &[u8]) -> Vec<u8> {
    ad(0x16, &[&uuid.to_le_bytes()[..], data].concat())
}

/// What a public broadcast announces.
pub fn broadcast_data(id: u32, name: &str, features: u8) -> Vec<u8> {
    [service(BROADCAST, &id.to_le_bytes()[..3]), service(PUBLIC_BROADCAST, &[features, 0]), ad(BROADCAST_NAME, name.as_bytes())].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extended_header() {
        let aux = Aux { channel: 17, phy: 2 };
        let point = pdu(None, 0x2321, Some(aux), &[]);
        assert_eq!(read(&point[2..]), Some(Extended { adi: Some(0x2321), aux: Some(aux), ..Default::default() }));
        let address = [1, 2, 3, 4, 5, 0xC6];
        let full = pdu(Some(address), 0x2321, None, &ad(0x09, b"Demo"));
        let e = read(&full[2..]).unwrap();
        assert_eq!((e.address, e.adi, e.aux, e.data), (Some(&address[..]), Some(0x2321), None, &[5, 0x09, b'D', b'e', b'm', b'o'][..]));
        // every field at once: 6 + 6 + 1 + 2 + 3 + 18 + 1 octets after the flags, and the controller's own data after them
        let mut header = vec![0x7F];
        header.extend([0xA0; 6]);
        header.extend([0xB0; 6]);
        header.push(0xC0);
        header.extend([0x34, 0x12]);
        header.extend([5, 0, 1 << 5]);
        header.extend([0xD0; 18]);
        header.extend([(-7i8) as u8, 0xEE, 0xEE]);
        let payload = [&[header.len() as u8 | 1 << 6], &header[..], &[0x55]].concat();
        let want = Extended { address: Some(&[0xA0; 6]), adi: Some(0x1234), aux: Some(Aux { channel: 5, phy: 1 }), tx_power: Some(-7), data: &[0x55] };
        assert_eq!(read(&payload), Some(want));
        // no header at all, and headers that don't fit
        assert_eq!(read(&[0, 9]), Some(Extended { data: &[9], ..Default::default() }));
        assert_eq!(read(&[]), None);
        assert_eq!(read(&[4, 1, 2]), None);
        assert_eq!(read(&[3, 1, 2, 3]), None);
    }

    #[test]
    fn what_a_broadcast_announces() {
        let mut b = Broadcast::default();
        b.announced(BROADCAST, &[0xA1, 0x30, 0x5D]);
        b.named(b"Gym TV 2");
        // the public announcement was not there: the name may be a person's
        assert_eq!(b.clone().settled(), Some(Broadcast { id: Some(0x5D30A1), ..Default::default() }));
        b.announced(PUBLIC_BROADCAST, &[0b110, 0]);
        let b = b.settled().unwrap();
        assert_eq!((b.name.as_deref(), b.encrypted, b.standard, b.high), (Some("Gym TV 2"), Some(false), true, true));
        assert_eq!(Broadcast { name: Some("Nameless".into()), encrypted: Some(true), ..Default::default() }.settled(), None);
    }

    #[test]
    fn whole_structures() {
        assert!(whole(&ad(0x09, b"Demo")));
        assert!(whole(&[2, 1, 6, 0, 0]));
        assert!(!whole(&[9, 1, 6]));
    }
}
