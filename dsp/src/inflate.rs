//! Taking a file out of a ZIP archive: the texts of EMWIN come one to an archive (xrit.rs). "Deflate" as RFC 1951 has it,
//! and only the first file.

/// Codes of a Huffman table: how many there are of each length, and their symbols in order.
struct Codes {
    count: [u16; 16],
    symbols: Vec<u16>,
}

impl Codes {
    fn new(lengths: &[u8]) -> Codes {
        let mut count = [0; 16];
        lengths.iter().for_each(|&l| count[l as usize] += 1);
        count[0] = 0;
        let mut symbols: Vec<u16> = (0..lengths.len() as u16).filter(|&s| lengths[s as usize] > 0).collect();
        symbols.sort_by_key(|&s| (lengths[s as usize], s));
        Codes { count, symbols }
    }
}

/// Bits, the first one the lowest of its octet.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: u32) -> Option<usize> {
        let mut v = 0;
        for i in 0..n {
            v |= (*self.data.get(self.at / 8)? as usize >> (self.at % 8) & 1) << i;
            self.at += 1;
        }
        Some(v)
    }

    fn symbol(&mut self, c: &Codes) -> Option<usize> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= self.take(1)? as i32;
            let n = c.count[len] as i32;
            if code - first < n {
                return c.symbols.get((index + code - first) as usize).map(|&s| s as usize);
            }
            (index, first, code) = (index + n, (first + n) << 1, code << 1);
        }
        None
    }
}

/// What symbols from 257 on, and distances, start from, and the bits that follow each.
const LENGTHS: [(u16, u8); 29] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2),
    (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5),
    (227, 5), (258, 0),
];
/// The order in which a block gives the lengths of the codes for its lengths.
const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// `data` as it was before it was deflated; None when it is broken or gives more than `most` octets.
pub(crate) fn inflate(data: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut r = Reader { data, at: 0 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = r.take(1)? == 1;
        let (codes, distances) = match r.take(2)? {
            0 => {
                r.at = r.at.next_multiple_of(8);
                let (len, not) = (r.take(16)?, r.take(16)?);
                if len != not ^ 0xFFFF || out.len() + len > most {
                    return None;
                }
                out.extend_from_slice(data.get(r.at / 8..r.at / 8 + len)?);
                r.at += 8 * len;
                if last {
                    return Some(out);
                }
                continue;
            }
            1 => {
                let l: Vec<u8> = (0..288).map(|s| if s < 144 { 8 } else if s < 256 { 9 } else if s < 280 { 7 } else { 8 }).collect();
                (Codes::new(&l), Codes::new(&[5; 30]))
            }
            2 => {
                let (n, d, c) = (r.take(5)? + 257, r.take(5)? + 1, r.take(4)? + 4);
                let mut l = [0u8; 19];
                for &i in &ORDER[..c] {
                    l[i] = r.take(3)? as u8;
                }
                let lengths = Codes::new(&l);
                let mut l: Vec<u8> = Vec::with_capacity(n + d);
                while l.len() < n + d {
                    let (v, times) = match r.symbol(&lengths)? {
                        16 => (*l.last()?, 3 + r.take(2)?),
                        17 => (0, 3 + r.take(3)?),
                        18 => (0, 11 + r.take(7)?),
                        s => (s as u8, 1),
                    };
                    l.resize(l.len() + times, v);
                }
                (Codes::new(&l[..n]), Codes::new(&l[n..n + d]))
            }
            _ => return None,
        };
        loop {
            let s = r.symbol(&codes)?;
            if s == 256 {
                break;
            }
            if s < 256 {
                out.push(s as u8);
            } else {
                let &(from, bits) = LENGTHS.get(s - 257)?;
                let len = from as usize + r.take(bits as u32)?;
                let d = r.symbol(&distances)?;
                // two distances for every number of bits that follow, after the first two pairs
                let more = (d / 2).saturating_sub(1) as u32;
                let back = if d < 4 { d + 1 } else { ((2 + (d & 1)) << more) + 1 + r.take(more)? };
                let start = out.len().checked_sub(back)?;
                (start..start + len).for_each(|i| out.push(out[i]));
            }
            if out.len() > most {
                return None;
            }
        }
        if last {
            return Some(out);
        }
    }
}

/// The first file of a ZIP archive, and its name.
pub(crate) fn unzip(d: &[u8], most: usize) -> Option<(String, Vec<u8>)> {
    if !d.starts_with(b"PK\x03\x04") || d.len() < 30 {
        return None;
    }
    let word = |at: usize| d[at] as usize | (d[at + 1] as usize) << 8;
    let (flags, method, name, extra) = (word(6), word(8), word(26), word(28));
    let from = 30 + name + extra;
    let data = d.get(from..)?;
    let file = match method {
        // its length stands in front of it, unless it follows
        0 if flags & 8 == 0 => data.get(..word(18) | word(20) << 16).filter(|f| f.len() <= most)?.to_vec(),
        8 if flags & 1 == 0 => inflate(data, most)?,
        _ => return None,
    };
    Some((String::from_utf8_lossy(&d[30..30 + name]).into_owned(), file))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up forecast zipped by Python's zipfile, and the start of it deflated by zlib with the fixed codes.
    const ZIPPED: &[&str] = &[
        "504b030414000000080000002150f73c2c61cf000000000500000a0000004d41444555502e5458548594410ac2301045f78277c801543a93",
        "49932e8b6da1d856b18af7bf8975f54186df5d20bcc5e7bd641a973e54e13e8436cc6dd79fdf8f30dc9ffdb55d5fa7f019976ebbbd6dc7b5",
        "6fd7ed385f8e87e9c708656206648094426a800aa048211140119051c80aa00c28f14d099002aaf926055403ca146ac00898c227d58012a0",
        "864f8abe5b1e8456ae5ce1496457aef024cc5cbbc29b88e2ea151e8514d7aff02a92eb577815a6ae61e15968e32a161e86d4bee39d32fcf7",
        "cbc3b0ca75ac3c0ccdae63e56588b98e75e7b7f857fc05504b0102140314000000080000002150f73c2c61cf000000000500000a00000000",
        "000000000000008001000000004d41444555502e545854504b0506000000000100010038000000f70000000000",
    ];
    const FIXED: &[&str] = &[
        "f3f1f473553050f077537054f0757471d50d0d5070f30f7275760c0ed15108f7f47301ca7a0399c1ae8ec140a6af1e2f970f488f215e3dc6",
        "e6084d26084d4678351999203459203419e3d5646888d0648cd06482579389054293394293297e3f0100",
    ];

    fn hex(s: &[&str]) -> Vec<u8> {
        let s = s.concat();
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn archives_open() {
        let text: String = (0..24).map(|i| format!("LINE {i} OF A MADE-UP FORECAST, WIND {} KT, SEAS {} M.\r\n", i * 37 % 50, i * 13 % 9)).collect();
        assert_eq!(unzip(&hex(ZIPPED), 1 << 16), Some(("MADEUP.TXT".into(), text.clone().into_bytes())));
        assert_eq!(inflate(&hex(FIXED), 1 << 16).as_deref(), Some(&text.as_bytes()[..300]));
        // stored as it is, more than asked for, broken off, no archive
        assert_eq!(inflate(&[1, 3, 0, 0xFC, 0xFF, b'a', b'b', b'c'], 10).as_deref(), Some(&b"abc"[..]));
        assert_eq!(unzip(&hex(ZIPPED), 100), None);
        assert_eq!(unzip(&hex(ZIPPED)[..150], 1 << 16), None);
        assert_eq!(unzip(b"LINE 1 OF NO ARCHIVE AT ALL, JUST TEXT", 1 << 16), None);
        let mut g = crate::voice::Lcg(2);
        for _ in 0..300 {
            let junk: Vec<u8> = (0..200).map(|_| ((g.next() + 0.5) * 255.9) as u8).collect();
            assert!(inflate(&junk, 5000).is_none_or(|v| v.len() <= 5000));
        }
    }
}
