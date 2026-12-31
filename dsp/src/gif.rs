//! The first picture of a GIF file (89a), in shades of grey: the National Weather Service's charts that GOES passes on
//! come so (xrit.rs). Written from CompuServe's description, checked against giflib and ImageMagick.

/// A picture and its samples, row by row.
#[derive(Debug, PartialEq)]
pub(crate) struct Picture {
    pub width: usize,
    pub height: usize,
    pub grey: Vec<u8>,
}

/// More pixels than any of these charts has.
const MOST_PIXELS: usize = 1 << 25;

/// The file's first picture, with what is missing at its end left black. None when it is no GIF.
pub(crate) fn decode(d: &[u8]) -> Option<Picture> {
    if !d.starts_with(b"GIF8") {
        return None;
    }
    let word = |at: usize| Some(*d.get(at)? as usize | (*d.get(at + 1)? as usize) << 8);
    // the light of a palette's colours, as Rec. 601 weighs them
    let palette = |at: usize, flags: u8| -> Option<Vec<u8>> {
        let p = d.get(at..at + 3 * (2usize << (flags & 7)))?;
        Some(p.chunks(3).map(|c| ((299 * c[0] as u32 + 587 * c[1] as u32 + 114 * c[2] as u32 + 500) / 1000) as u8).collect())
    };
    let flags = *d.get(10)?;
    let mut at = 13;
    let mut colours = Vec::new();
    if flags & 0x80 != 0 {
        colours = palette(at, flags)?;
        at += 3 * colours.len();
    }
    // extensions first: blocks to be passed over, up to an empty one
    while *d.get(at)? == 0x21 {
        at += 2;
        while *d.get(at)? != 0 {
            at += 1 + d[at] as usize;
        }
        at += 1;
    }
    if d[at] != 0x2C {
        return None;
    }
    let (width, height, flags) = (word(at + 5)?, word(at + 7)?, *d.get(at + 9)?);
    at += 10;
    if flags & 0x80 != 0 {
        colours = palette(at, flags)?;
        at += 3 * colours.len();
    }
    if width * height == 0 || width * height > MOST_PIXELS {
        return None;
    }
    let least = *d.get(at)?;
    at += 1;
    let mut data = Vec::new();
    while let Some(&n) = d.get(at).filter(|&&n| n != 0) {
        data.extend_from_slice(&d[at + 1..(at + 1 + n as usize).min(d.len())]);
        at += 1 + n as usize;
    }
    let pixels = unpack(&data, least, width * height)?;
    // interlaced: every 8th row, those halfway between, and so on
    let order: Vec<usize> = if flags & 0x40 != 0 {
        [(0, 8), (4, 8), (2, 4), (1, 2)].iter().flat_map(|&(from, step)| (from..height).step_by(step)).collect()
    } else {
        (0..height).collect()
    };
    let mut grey = vec![0; width * height];
    for (row, y) in pixels.chunks(width).zip(order) {
        for (x, &p) in row.iter().enumerate() {
            grey[y * width + x] = colours.get(p as usize).copied().unwrap_or(0);
        }
    }
    Some(Picture { width, height, grey })
}

/// Lempel, Ziv and Welch's codes, from `least` + 1 bits up to 12, undone, up to `most` octets.
fn unpack(data: &[u8], least: u8, most: usize) -> Option<Vec<u8>> {
    if !(1..=8).contains(&least) {
        return None;
    }
    let (clear, end) = (1usize << least, (1usize << least) + 1);
    // each code as the code it continues and its last octet
    let mut table: Vec<(u16, u8)> = Vec::with_capacity(4096);
    let mut out = Vec::with_capacity(most);
    let (mut held, mut bits, mut size) = (0u32, 0u32, least as u32 + 1);
    let mut before: Option<usize> = None;
    let mut word = Vec::new();
    for &b in data {
        held |= (b as u32) << bits;
        bits += 8;
        while bits >= size {
            let code = held as usize & ((1 << size) - 1);
            (held, bits) = (held >> size, bits - size);
            if code == clear {
                table.clear();
                (size, before) = (least as u32 + 1, None);
                continue;
            }
            if code == end || out.len() >= most {
                out.truncate(most);
                return Some(out);
            }
            let next = end + 1 + table.len();
            if code > next || (code == next && before.is_none()) {
                return Some(out);
            }
            // the code being made is the one before and its own first octet
            let mut c = if code == next { before? } else { code };
            word.clear();
            while c > end {
                let (prefix, last) = table[c - end - 1];
                word.push(last);
                c = prefix as usize;
            }
            word.push(c as u8);
            let first = c as u8;
            out.extend(word.iter().rev());
            if code == next {
                out.push(first);
            }
            if let Some(p) = before.filter(|_| next < 4096) {
                table.push((p as u16, first));
                if next + 1 == 1 << size && size < 12 {
                    size += 1;
                }
            }
            before = Some(code);
        }
    }
    out.truncate(most);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 24 × 19 pixels made up for the purpose in 16 colours, interlaced, and in 7, by ImageMagick, and the grey of what it
    /// reads back.
    const INTERLACED: &[&str] = &[
        "47494638396118001300f30000cf300eec1320b14e0f9867299d625ed02f51629d344fb1725fa0582fd0730ef16a23dc50bd428753ac8838",
        "c78500000021f90400000000002c00000000180013004004a350080082bda168c2113a47e23852290c83a11a4babbcb0d8589484ae86a77b",
        "1cc130120a2653e8e940c84683523be15a0bd82b9138282795a165d3f1241ba6262ae5a59aa90eb0e9b6824a63e94b8dcd822ea84804479c",
        "c2e5763d053f40425a44455d486958861a88045e5f414c7c909166566a26276c087631329b636d2e6f0a324c367d75a5526833017ca47698",
        "9972009c389e55203a1c0cb173ab2a3b3cbf3f11003b",
    ];
    const INTERLACED_GREY: &[&str] = &[
        "64645c5c5555555555555563636373737384848d8d959595645c5c555555555555555563636373737384848d8d8d958d645c5c5555555555",
        "55555563637373738484848d8d8d8d8d645c5c5555555555555563636373737384848d8d8d8d8d8d64645c5c555555555563637373738484",
        "848d8d8d8d8d8d8d64645c5c5c5c5c5c64646f6f738484848d8d9595958d8d8d646464645c5c64646f6f6f7f84848d95959595959595958d",
        "646464646464646f6f6f7f7f84959595959e9e9e9595958d6464646464646f6f7f7f7f7f9595959e9e9e9e9e9e95958d64646464646f6f6f",
        "7f7f7f9595959e9e9e9e9e9e9e95958d64646464646f6f7f7f7f7f9595959e9e9e9e9e9e9e95958d5c5c5c64646f6f7f7f7f959595959e9e",
        "9e9e9e9e9595958d5c5c5c5c64646f7f7f7f7f9595959e9e9e9e9e95958d8d8d55555c5c64646f6f7f7f7f9595959595959595958d8d8d8d",
        "5555555c5c646f6f7f7f7f959595959595958d8d8d8473735555555c5c646f6f7f7f7f7f8495958d8d8d84848473736f55555c5c64646f6f",
        "7f7f7f7f848484848484847373736f6f555c5c5c646f6f7f7f7f7f7f8484848484847373736f6f6f5c5c64646f6f7f7f7f7f7f7f84848484",
        "84737373636f6f6f",
    ];
    const PLAIN: &[&str] = &[
        "47494638396118001300f20000df2018a75819aa555b59a66220df61629d346b948700000021f90400000000002c00000000180013000003",
        "6c1801dc0e228a412921ea69396b5d9ac37995918590649094096e52c1b6cacb285121571741d7c09a8ed7bb0c5c41e1ae583c26153a1d73",
        "3a7806a253ea335ac832070d20d7db3b3a9452f2d17046abd76de8905a12c4afd1194572e7ce0c1c616843241c1137838415861109003b",
    ];
    const PLAIN_GREY: &[&str] = &[
        "686858585858585858585858586f6f6f6f87878787879898686858585858585858585858586f6f6f6f878787878787876858585858585858",
        "585858586f6f6f6f878787878787878668685858585858585858586f6f6f6f868787878787878786686858585858585858586f6f6f6f7f87",
        "8787878787878786686868585858585868686f6f7f7f8787878798989887878668686868686868686868687f7f8787879898989898988786",
        "686868686868686868687f7f87879898989898989898878668686868686868687f7f7f7f9898989898989898989898876868686868686868",
        "7f7f7f98989898989898989898989887686868686868687f7f7f7f98989898989898989898989887585858686868687f7f7f7f9898989898",
        "9898989898988786585858586868687f7f7f7f9898989898989898989887868658585858686868687f7f7f98989898989898989887878686",
        "58585858686868687f7f7f8798989898989887878787866f58585858686868687f7f7f7f8787878787878787876f6f6f5858585868686868",
        "7f7f7f7f87878787878787866f6f6f6f585858686868687f7f7f7f7f8787878787876f6f6f6f6f6f5858686868687f7f7f7f7f7f87878787",
        "876f6f6f6f6f6f6f",
    ];

    fn hex(s: &[&str]) -> Vec<u8> {
        let s = s.concat();
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn files_decode_as_imagemagick_decodes_them() {
        for (file, grey) in [(INTERLACED, INTERLACED_GREY), (PLAIN, PLAIN_GREY)] {
            assert_eq!(decode(&hex(file)), Some(Picture { width: 24, height: 19, grey: hex(grey) }));
        }
        // broken off, the rest stays black; and no GIF
        let file = hex(PLAIN);
        let (whole, cut) = (hex(PLAIN_GREY), decode(&file[..file.len() - 40]).unwrap().grey);
        let same = cut.iter().zip(&whole).take_while(|(a, b)| a == b).count();
        assert!((24..24 * 18).contains(&same) && cut[same + 24..].iter().all(|&v| v == 0), "{same}");
        assert_eq!(decode(&[0; 100]), None);
        assert_eq!(decode(b"GIF89a"), None);
    }
}
