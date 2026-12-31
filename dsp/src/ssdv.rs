//! SSDV: pictures in packets of 256 bytes, which radio amateurs send from balloons. A picture is a JPEG without its
//! headers and markers, cut so that each packet says which block of the picture begins where in it. A lost packet leaves a
//! gap and no more, and the picture grows as the packets come. Written from the UKHAS guide to the format and the facts in
//! its reference code (the tables, the order of the fields).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Serialize;

use crate::jpeg::{self, Bits};
use crate::rs::ReedSolomon;

pub const PACKET: usize = 256;
const SYNC: u8 = 0x55;
/// The type of a packet with a Reed-Solomon code behind its data, and of one without.
const CODED: u8 = 0x66;
const PLAIN: u8 = 0x67;
const HEADER: usize = 15;
const PARITY: usize = 32;
/// The most pictures kept, the newest last.
const PICTURES: usize = 4;
const LETTERS: &[u8; 40] = b"-0123456789---ABCDEFGHIJKLMNOPQRSTUVWXYZ";

static RS: LazyLock<ReedSolomon> = LazyLock::new(|| ReedSolomon::new(0x187, 11, 112, PARITY));

/// The steps of the coefficients in the zig-zag order, of light and of colour: those of T.81's annex K made even.
const STEPS: [[u8; 64]; 2] = [
    [
        16, 12, 12, 14, 12, 10, 16, 14, 14, 14, 18, 18, 16, 20, 24, 40, 26, 24, 22, 22, 24, 50, 36, 38, 30, 40, 58, 52, 62, 60, 58, 52, 56, 56, 64, 72,
        92, 78, 64, 68, 88, 70, 56, 56, 80, 110, 82, 88, 96, 98, 104, 104, 104, 62, 78, 114, 122, 112, 100, 120, 92, 102, 104, 100,
    ],
    [
        18, 18, 18, 22, 22, 22, 48, 26, 26, 48, 100, 66, 56, 66, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100,
        100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100,
        100, 100,
    ],
];
/// What the eight qualities make of them, in %.
const SCALES: [i32; 8] = [5000, 357, 172, 116, 100, 58, 28, 0];

/// The steps in the order of the rows.
fn steps(colour: bool, quality: usize) -> [i32; 64] {
    let mut out = [0; 64];
    for (k, &z) in jpeg::ZIGZAG.iter().enumerate() {
        out[z as usize] = ((STEPS[colour as usize][k] as i32 * SCALES[quality] + 50) / 100).clamp(1, 255);
    }
    out
}

fn crc32(d: &[u8]) -> u32 {
    !d.iter().fold(!0u32, |c, &b| (0..8).fold(c ^ b as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }))
}

fn callsign(mut v: u32) -> Option<String> {
    let mut s = String::new();
    while v > 0 {
        s.push(LETTERS[(v % 40) as usize] as char);
        v /= 40;
    }
    (s.len() <= 6).then_some(s)
}

/// What the packets of one picture agree on.
#[derive(Clone, Debug, PartialEq)]
struct Shape {
    callsign: String,
    image: u8,
    width: usize,
    height: usize,
    quality: usize,
    /// Blocks of light for one of each colour, across and down.
    across: usize,
    down: usize,
}

#[derive(Clone, Debug)]
struct Piece {
    last: bool,
    /// The first unit of the picture that begins here, and at which byte.
    begins: Option<(usize, usize)>,
    data: Vec<u8>,
}

/// A packet whose check held.
fn read(p: &[u8; PACKET]) -> Option<(Shape, u16, Piece)> {
    let whole = |p: &[u8; PACKET]| {
        let end = match p[1] {
            CODED => PACKET - PARITY - 4,
            PLAIN => PACKET - 4,
            _ => return None,
        };
        (crc32(&p[1..end]).to_be_bytes() == p[end..end + 4]).then_some(end)
    };
    let mut p = *p;
    let end = match whole(&p) {
        Some(end) => end,
        None => {
            RS.correct(&mut p[1..]).filter(|_| p[1] == CODED)?;
            whole(&p)?
        }
    };
    let word = |i: usize| u16::from_be_bytes([p[i], p[i + 1]]);
    let flags = p[11];
    let (across, down) = [(2, 2), (1, 2), (2, 1), (1, 1)][flags as usize & 3];
    let shape = Shape {
        callsign: callsign(u32::from_be_bytes([p[2], p[3], p[4], p[5]]))?,
        image: p[6],
        width: p[9] as usize * 16,
        height: p[10] as usize * 16,
        quality: (flags as usize >> 3 & 7) ^ 4,
        across,
        down,
    };
    let units = shape.width * shape.height / (64 * across * down);
    let (at, unit) = (p[12] as usize, word(13) as usize);
    let begins = (at != 0xFF && unit != 0xFFFF).then_some((unit, at));
    if units == 0 || begins.is_some_and(|(unit, at)| unit >= units || at >= end - HEADER) {
        return None;
    }
    Some((shape, word(7), Piece { last: flags & 4 != 0, begins, data: p[HEADER..end].to_vec() }))
}

/// A picture on its way.
pub struct Picture {
    id: u32,
    shape: Shape,
    pieces: BTreeMap<u16, Piece>,
    /// When its first packet came and its last, s of the stream.
    pub at_s: f64,
    pub last_s: f64,
}

/// What the page needs to know to ask for a picture and to name it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct About {
    pub id: u32,
    pub callsign: String,
    pub width: usize,
    pub height: usize,
    pub packets: usize,
    /// Every packet from the first to the last.
    pub whole: bool,
    /// More of it may come.
    pub open: bool,
    pub at_s: f64,
    pub last_s: f64,
}

impl Picture {
    fn whole(&self) -> bool {
        self.pieces.last_key_value().is_some_and(|(&id, p)| p.last && self.pieces.len() == id as usize + 1)
    }

    /// The picture as far as it came, red, green, blue and how much there is: nothing where a packet is missing.
    pub fn rgba(&self) -> Vec<u8> {
        let Shape { width, height, quality, across, down, .. } = self.shape;
        let mut planes = [vec![0f32; width * height], vec![0f32; width * height], vec![0f32; width * height]];
        let mut there = vec![false; width * height / (64 * across * down)];
        let q = [steps(false, quality), steps(true, quality)];
        // runs of packets that follow each other: a unit may go on in the next one
        let mut run: (Vec<u8>, Vec<(usize, usize)>) = Default::default();
        let mut before = None;
        for (&id, piece) in &self.pieces {
            if before.is_some_and(|b: u16| b + 1 != id) {
                self.draw(&std::mem::take(&mut run), &q, &mut planes, &mut there);
            }
            run.1.extend(piece.begins.map(|(unit, at)| (unit, run.0.len() + at)));
            run.0.extend(&piece.data);
            before = Some(id);
        }
        self.draw(&run, &q, &mut planes, &mut there);
        let columns = width / (8 * across);
        let mut out = Vec::with_capacity(width * height * 4);
        for i in 0..width * height {
            let (x, y) = (i % width, i / width);
            if !there[y / (8 * down) * columns + x / (8 * across)] {
                out.extend([0; 4]);
                continue;
            }
            let [l, b, r] = [planes[0][i] + 128.0, planes[1][i], planes[2][i]];
            let rgb = [l + 1.402 * r, l - 0.344_14 * b - 0.714_14 * r, l + 1.772 * b];
            out.extend(rgb.map(|v| v.round().clamp(0.0, 255.0) as u8));
            out.push(255);
        }
        out
    }

    /// The units of one run of packets.
    fn draw(&self, (data, marks): &(Vec<u8>, Vec<(usize, usize)>), q: &[[i32; 64]; 2], planes: &mut [Vec<f32>; 3], there: &mut [bool]) {
        let Shape { width, across, down, .. } = self.shape;
        let columns = width / (8 * across);
        let (light, colour) = (jpeg::tables(), jpeg::colour_tables());
        for (k, &(first, at)) in marks.iter().enumerate() {
            let next = marks.get(k + 1).map_or(there.len(), |m| m.0).min(there.len());
            // each packet begins anew: at a whole byte, with levels that count from nothing
            let mut r = Bits::new(&data[at..]);
            let mut level = [0i32; 3];
            for unit in first..next {
                let blocks: Option<Vec<[f32; 64]>> = (0..across * down + 2)
                    .map(|b| {
                        let c = (b + 1).saturating_sub(across * down);
                        let (dc, ac) = if c == 0 { light } else { colour };
                        jpeg::block(&mut r, dc, ac, &q[(c > 0) as usize], &mut level[c]).map(|f| jpeg::idct(&f))
                    })
                    .collect();
                let Some(blocks) = blocks else { break };
                there[unit] = true;
                let (x0, y0) = (unit % columns * 8 * across, unit / columns * 8 * down);
                for i in 0..64 * across * down {
                    let (x, y) = (i % (8 * across), i / (8 * across));
                    let to = (y0 + y) * width + x0 + x;
                    planes[0][to] = blocks[y / 8 * across + x / 8][y % 8 * 8 + x % 8];
                    let small = y / down * 8 + x / across;
                    planes[1][to] = blocks[across * down][small];
                    planes[2][to] = blocks[across * down + 1][small];
                }
            }
        }
    }
}

/// The pictures of one stream, the newest last.
#[derive(Default)]
pub struct Album {
    pictures: Vec<Picture>,
    begun: u32,
}

impl Album {
    pub fn about(&self) -> Vec<About> {
        let last = self.pictures.len().saturating_sub(1);
        let of = |(i, x): (usize, &Picture)| {
            let Shape { callsign, width, height, .. } = x.shape.clone();
            About { id: x.id, callsign, width, height, packets: x.pieces.len(), whole: x.whole(), open: i == last && !x.whole(), at_s: x.at_s, last_s: x.last_s }
        };
        self.pictures.iter().enumerate().map(of).collect()
    }

    /// The picture with this id as far as it came (`Picture::rgba`), None for one that is there no more.
    pub fn rgba(&self, id: u32) -> Option<Vec<u8>> {
        self.pictures.iter().find(|x| x.id == id).map(Picture::rgba)
    }

    /// Takes in a packet that came at `t` and gives whose it is.
    pub fn add(&mut self, t: f64, p: &[u8; PACKET]) -> Option<String> {
        let (shape, id, piece) = read(p)?;
        let callsign = shape.callsign.clone();
        // the numbers of pictures come round, and a restarted transmitter begins with the same ones again
        let again = |x: &Picture| x.whole() && t - x.last_s > 30.0 || x.pieces.get(&id).is_some_and(|had| had.data != piece.data);
        let at = self.pictures.iter().rposition(|x| x.shape == shape).filter(|&i| !again(&self.pictures[i]));
        let i = at.unwrap_or_else(|| {
            self.begun += 1;
            self.pictures.push(Picture { id: self.begun, shape, pieces: BTreeMap::new(), at_s: t, last_s: t });
            if self.pictures.len() > PICTURES {
                self.pictures.remove(0);
            }
            self.pictures.len() - 1
        });
        let x = &mut self.pictures[i];
        x.pieces.insert(id, piece);
        x.last_s = t;
        Some(callsign)
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A picture of `rgb` as its packets, with a colour for every four points of light.
pub fn encode(name: &str, image: u8, width: usize, rgb: &[[u8; 3]], quality: usize, coded: bool) -> Vec<[u8; PACKET]> {
    let height = rgb.len() / width;
    let q = [steps(false, quality), steps(true, quality)];
    let who = name.bytes().rev().fold(0u32, |v, b| v * 40 + LETTERS.iter().position(|&l| l == b).unwrap_or(0) as u32);
    let room = if coded { PACKET - PARITY - 4 } else { PACKET - 4 } - HEADER;
    let ycc = |x: usize, y: usize| {
        let [r, g, b] = rgb[y * width + x].map(|v| v as f32);
        let l = 0.299 * r + 0.587 * g + 0.114 * b;
        [l - 128.0, (b - l) * 0.564_33, (r - l) * 0.713_27]
    };
    // the bits of the whole picture, and where in them each packet's first unit begins
    let mut bits: Vec<u8> = Vec::new();
    let mut begins: Vec<Option<(usize, usize)>> = Vec::new();
    let mut level = [0i32; 3];
    for unit in 0..width * height / 256 {
        if begins.len() * room * 8 <= bits.len() + 7 {
            bits.resize(bits.len().next_multiple_of(8), 1);
            begins.resize(bits.len() / 8 / room, None);
            begins.push(Some((unit, bits.len() / 8 % room)));
            level = [0; 3];
        }
        let (x0, y0) = (unit % (width / 16) * 16, unit / (width / 16) * 16);
        for b in 0..6 {
            let c = (b + 1usize).saturating_sub(4);
            let samples: [f32; 64] = std::array::from_fn(|i| {
                let (x, y) = (i % 8, i / 8);
                if c == 0 {
                    return ycc(x0 + b % 2 * 8 + x, y0 + b / 2 * 8 + y)[0];
                }
                (0..4).map(|k| ycc(x0 + 2 * x + k % 2, y0 + 2 * y + k / 2)[c]).sum::<f32>() / 4.0
            });
            let (dc, ac) = if c == 0 { jpeg::tables() } else { jpeg::colour_tables() };
            jpeg::put_block(&mut bits, &jpeg::fdct(&samples), dc, ac, &q[(c > 0) as usize], &mut level[c]);
        }
    }
    bits.resize(bits.len().next_multiple_of(8), 1);
    let mut data: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0, |v, b| v << 1 | b)).collect();
    let packets = data.len().div_ceil(room);
    data.resize(packets * room, 0x55);
    begins.resize(packets, None);
    (0..packets)
        .map(|i| {
            let mut p = [0; PACKET];
            let last = i + 1 == packets;
            p[0] = SYNC;
            p[1] = if coded { CODED } else { PLAIN };
            p[2..6].copy_from_slice(&who.to_be_bytes());
            p[6] = image;
            p[7..9].copy_from_slice(&(i as u16).to_be_bytes());
            (p[9], p[10]) = ((width / 16) as u8, (height / 16) as u8);
            p[11] = ((quality ^ 4) << 3) as u8 | (last as u8) << 2;
            let (unit, at) = begins[i].map_or((0xFFFF, 0xFF), |(unit, at)| (unit as u16, at as u8));
            p[12] = at;
            p[13..15].copy_from_slice(&unit.to_be_bytes());
            let end = HEADER + room;
            p[HEADER..end].copy_from_slice(&data[i * room..][..room]);
            let crc = crc32(&p[1..end]);
            p[end..end + 4].copy_from_slice(&crc.to_be_bytes());
            if coded {
                let parity = RS.parity(&p[1..end + 4]);
                p[end + 4..].copy_from_slice(&parity);
            }
            p
        })
        .collect()
}

/// A packet without the code, of a picture with another number.
pub fn renumbered(p: &[u8; PACKET], image: u8) -> [u8; PACKET] {
    let mut p = *p;
    p[6] = image;
    let crc = crc32(&p[1..PACKET - 4]);
    p[PACKET - 4..].copy_from_slice(&crc.to_be_bytes());
    p
}

/// The demo's picture: the ground from high up under a black sky, with the balloon's shadow of a sun on it.
pub fn demo_picture(width: usize, height: usize) -> Vec<[u8; 3]> {
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0)) };
    (0..width * height)
        .map(|i| {
            let (x, y) = ((i % width) as f32 / width as f32 - 0.5, (i / width) as f32 / height as f32);
            // the horizon bends down to both sides
            let below = y - 0.42 - 0.35 * x * x;
            let c = if below < 0.0 {
                mix([150.0, 195.0, 240.0], [4.0, 8.0, 30.0], (-below * 5.0).powf(0.7))
            } else {
                let far = 1.0 / (below + 0.06);
                let (u, v) = (x * far * 1.7, far * 1.3);
                let fields = (u * 2.1 + (v * 0.7).sin()).sin() * (v * 1.9 + (u * 1.3).cos()).sin();
                let cloud = ((u * 0.9 + v * 0.45).sin() * (v * 0.6 - u * 0.35).cos() - 0.35) * 2.2;
                let land = mix([52.0, 88.0, 46.0], [138.0, 128.0, 84.0], fields * 0.5 + 0.5);
                mix(mix(land, [244.0, 246.0, 250.0], cloud), [168.0, 198.0, 232.0], (far - 4.0) / 11.0)
            };
            c.map(|v| v.round().clamp(0.0, 255.0) as u8)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(packets: &[[u8; PACKET]]) -> Album {
        let mut a = Album::default();
        packets.iter().enumerate().for_each(|(i, p)| {
            a.add(i as f64 * 0.03, p);
        });
        a
    }

    /// How far apart two pictures are on average, a level of a colour, where the first has anything; and that share of it.
    fn apart(rgba: &[u8], rgb: &[[u8; 3]]) -> (f64, f64) {
        let there: Vec<_> = rgba.chunks(4).zip(rgb).filter(|(a, _)| a[3] == 255).collect();
        let sum: f64 = there.iter().map(|(a, b)| (0..3).map(|i| a[i].abs_diff(b[i]) as f64).sum::<f64>() / 3.0).sum();
        (sum / there.len() as f64, there.len() as f64 / rgb.len() as f64)
    }

    #[test]
    fn callsigns_and_checks() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let p = encode("N0CALL", 3, 64, &demo_picture(64, 48), 4, false)[0];
        let (shape, id, _) = read(&p).unwrap();
        assert_eq!((shape.callsign.as_str(), shape.image, shape.width, shape.height, shape.quality, id), ("N0CALL", 3, 64, 48, 4, 0));
        for i in [1, 5, 100, 255] {
            let mut bad = p;
            bad[i] ^= 4;
            assert!(read(&bad).is_none(), "{i}");
        }
    }

    #[test]
    fn a_picture_comes_back_with_and_without_the_code() {
        let rgb = demo_picture(320, 240);
        for (coded, quality) in [(false, 4), (true, 5), (false, 6)] {
            let packets = encode("DEMO-1", 7, 320, &rgb, quality, coded);
            let a = album(&packets);
            assert_eq!(a.pictures.len(), 1);
            let about = &a.about()[0];
            assert!(about.whole && !about.open && about.packets == packets.len() && about.callsign == "DEMO-1", "{about:?}");
            let (levels, share) = apart(&a.pictures[0].rgba(), &rgb);
            assert!(levels < 5.0 && share == 1.0, "quality {quality}: {levels} levels apart, {share} of it");
        }
        // sixteen wrong bytes are what the code puts right
        let mut p = encode("DEMO-1", 7, 320, &rgb, 4, true)[1];
        (0..16).for_each(|i| p[3 + 15 * i] ^= 0x5A);
        assert!(read(&p).is_some());
        p[250] ^= 1;
        assert!(read(&p).is_none());
    }

    #[test]
    fn lost_packets_leave_gaps_only() {
        let rgb = demo_picture(320, 240);
        let mut packets = encode("DEMO-1", 7, 320, &rgb, 4, false);
        let all = packets.len();
        packets.remove(9);
        packets.drain(3..5);
        // in whatever order they come
        packets.reverse();
        let a = album(&packets);
        assert!(!a.about()[0].whole && a.about()[0].open);
        let (levels, share) = apart(&a.pictures[0].rgba(), &rgb);
        let lost = 1.0 - share;
        assert!(levels < 5.0 && lost > 2.0 / all as f64 && lost < 6.0 / all as f64, "{levels} levels apart, {lost} lost of {all}");
    }

    #[test]
    fn the_next_picture_with_the_same_number_is_another_one() {
        let (one, two) = (demo_picture(160, 128), demo_picture(320, 240));
        let dark: Vec<[u8; 3]> = one.iter().map(|c| c.map(|v| v / 2)).collect();
        let mut a = Album::default();
        for (rgb, width) in [(&one, 160), (&dark, 160), (&two, 320)] {
            encode("DEMO-1", 1, width, rgb, 4, false).iter().for_each(|p| {
                a.add(0.0, p);
            });
        }
        assert_eq!(a.about().iter().map(|p| (p.id, p.width, p.whole)).collect::<Vec<_>>(), [(1, 160, true), (2, 160, true), (3, 320, true)]);
    }
}
