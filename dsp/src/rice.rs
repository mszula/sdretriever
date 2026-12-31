//! Lossless compression of samples as CCSDS 121.0 has it, which weather satellites use for the lines of their pictures
//! (xrit.rs) and people call Rice's. Samples go in blocks, each coded in the way that takes least: as they are, split
//! into low bits and a run of zeros for the rest, in pairs, or as one of a number of blocks of zeros. What is coded is
//! the difference from the sample before, folded so that small ones either way are small numbers. A line begins anew
//! with a whole sample, and is filled up to whole blocks. For samples of 5 to 8 bits, where the number of a block's
//! option takes 3 bits. Written from the standard; checked on what our own encoder makes and on blocks worked out by
//! hand.

use crate::jpeg::Bits;

/// How the samples were coded: their bits, the samples in a block and those in a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rice {
    pub bits: u8,
    pub block: usize,
    pub line: usize,
}

/// Blocks of a segment, where a run of blocks of zeros ends at the latest.
const SEGMENT: usize = 64;

fn zeros(r: &mut Bits) -> Option<usize> {
    let mut n = 0;
    while r.bit()? == 0 {
        n += 1;
    }
    Some(n)
}

impl Rice {
    fn sound(&self) -> bool {
        (5..=8).contains(&self.bits) && matches!(self.block, 8 | 10 | 16 | 32) && (1..=1 << 14).contains(&self.line)
    }

    /// Up to `lines` lines from `data`; fewer when it ends or makes no sense before.
    pub fn decode(&self, data: &[u8], lines: usize) -> Vec<u8> {
        let mut out = Vec::new();
        if !self.sound() {
            return out;
        }
        let mut r = Bits::new(data);
        for _ in 0..lines {
            let Some(mut line) = self.folded(&mut r) else { break };
            self.unfold(&mut line);
            out.extend_from_slice(&line[..self.line]);
        }
        out
    }

    /// A line's numbers as coded, the first of them the first sample itself.
    fn folded(&self, r: &mut Bits) -> Option<Vec<u8>> {
        let blocks = self.line.div_ceil(self.block);
        let mut out: Vec<u8> = Vec::with_capacity(blocks * self.block);
        while out.len() < blocks * self.block {
            let at = out.len() / self.block;
            let option = r.take(3)? as u8;
            let pairs = option == 0 && r.bit()? == 1;
            let end = out.len() + self.block;
            if at == 0 {
                out.push(r.take(self.bits)? as u8);
            }
            match option {
                0 if pairs => {
                    // in the first pair of a line the first number stands for the sample already there
                    while out.len() < end {
                        let m = zeros(r)?;
                        let sum = (0..).take_while(|s| s * (s + 1) / 2 <= m).last()?;
                        let second = m - sum * (sum + 1) / 2;
                        if out.len() % 2 == 0 {
                            out.push(u8::try_from(sum - second).ok()?);
                        }
                        out.push(u8::try_from(second).ok()?);
                    }
                }
                0 => {
                    let left = blocks - at;
                    let run = match zeros(r)? {
                        n @ 0..=3 => n + 1,
                        // the rest of the segment
                        4 => left.min(SEGMENT - at % SEGMENT),
                        n => n,
                    };
                    if run > left {
                        return None;
                    }
                    out.resize((at + run) * self.block, 0);
                }
                7 => {
                    while out.len() < end {
                        out.push(r.take(self.bits)? as u8);
                    }
                }
                _ => {
                    let k = option - 1;
                    let from = out.len();
                    while out.len() < end {
                        out.push(u8::try_from(zeros(r)? << k).ok()?);
                    }
                    if k > 0 {
                        for v in &mut out[from..] {
                            *v |= r.take(k)? as u8;
                        }
                    }
                }
            }
        }
        Some(out)
    }

    fn top(&self) -> i32 {
        (1 << self.bits) - 1
    }

    fn unfold(&self, line: &mut [u8]) {
        let top = self.top();
        for i in 1..line.len() {
            let (before, v) = (line[i - 1] as i32, line[i] as i32);
            // either way as far as both have room, and further only the one that has
            let room = before.min(top - before);
            let d = if v > 2 * room {
                if before == room { v - room } else { room - v }
            } else if v % 2 == 0 {
                v / 2
            } else {
                -(v + 1) / 2
            };
            line[i] = (before + d).clamp(0, top) as u8;
        }
    }

    // ---------- synthesis (tests and the demo) ----------

    fn fold(&self, line: &[u8]) -> Vec<u8> {
        let top = self.top();
        let mut out = vec![line[0]];
        out.extend(line.windows(2).map(|p| {
            let (before, d) = (p[0] as i32, p[1] as i32 - p[0] as i32);
            let room = before.min(top - before);
            (if d.abs() > room { room + d.abs() } else if d >= 0 { 2 * d } else { -2 * d - 1 }) as u8
        }));
        out
    }

    /// Lines coded, each block in the shortest way, the last octet filled up with zeros.
    pub(crate) fn encode(&self, samples: &[u8]) -> Vec<u8> {
        let mut bits: Vec<u8> = Vec::new();
        for line in samples.chunks(self.line) {
            let mut line = line.to_vec();
            line.resize(line.len().div_ceil(self.block) * self.block, *line.last().unwrap());
            self.encode_line(&self.fold(&line), &mut bits);
        }
        bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |v, (i, &b)| v | b << (7 - i))).collect()
    }

    fn encode_line(&self, v: &[u8], out: &mut Vec<u8>) {
        fn put(out: &mut Vec<u8>, v: usize, n: u8) {
            out.extend((0..n).rev().map(|i| (v >> i & 1) as u8));
        }
        fn run(out: &mut Vec<u8>, n: usize) {
            out.resize(out.len() + n, 0);
            out.push(1);
        }
        let blocks: Vec<&[u8]> = v.chunks(self.block).collect();
        // what a block codes after the line's first sample
        let coded = |b: usize| &blocks[b][(b == 0) as usize..];
        let mut b = 0;
        while b < blocks.len() {
            let c = coded(b);
            let first = |out: &mut Vec<u8>| {
                if b == 0 {
                    put(out, v[0] as usize, self.bits);
                }
            };
            let same = (b..blocks.len().min((b / SEGMENT + 1) * SEGMENT)).take_while(|&i| coded(i).iter().all(|&x| x == 0)).count();
            if same > 0 {
                put(out, 0, 4);
                first(out);
                run(out, if same < 5 { same - 1 } else if (b + same) % SEGMENT == 0 || b + same == blocks.len() { 4 } else { same });
                b += same;
                continue;
            }
            let pairs: Vec<usize> = blocks[b].chunks(2).enumerate().map(|(i, p)| {
                let (x, y) = (if b == 0 && i == 0 { 0 } else { p[0] as usize }, p[1] as usize);
                (x + y) * (x + y + 1) / 2 + y
            }).collect();
            let split = |k: u8| c.iter().map(|&x| (x as usize >> k) + 1 + k as usize).sum::<usize>();
            let k = (0..=5).min_by_key(|&k| split(k)).unwrap();
            let (by_pairs, plain) = (1 + pairs.iter().map(|m| m + 1).sum::<usize>(), c.len() * self.bits as usize);
            if by_pairs < split(k).min(plain) {
                put(out, 1, 4);
                first(out);
                pairs.iter().for_each(|&m| run(out, m));
            } else if split(k) < plain {
                put(out, k as usize + 1, 3);
                first(out);
                c.iter().for_each(|&x| run(out, x as usize >> k));
                c.iter().for_each(|&x| put(out, x as usize, k));
            } else {
                put(out, 7, 3);
                first(out);
                c.iter().for_each(|&x| put(out, x as usize, self.bits));
            }
            b += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn octets(bits: &str) -> Vec<u8> {
        let b: Vec<u8> = bits.bytes().filter(|b| *b != b' ').map(|b| b - b'0').collect();
        b.chunks(8).map(|c| c.iter().enumerate().fold(0, |v, (i, &b)| v | b << (7 - i))).collect()
    }

    /// Lines of two blocks of 8, worked out from the standard's text.
    #[test]
    fn blocks_worked_out_by_hand() {
        let r = Rice { bits: 8, block: 8, line: 16 };
        // k = 1 (option 2): 100, then differences 1 −1 2 −2 0 3 −3, folded 2 1 4 3 0 6 5; runs of their halves, low bits.
        // Then two of zeros: one block, the last of the line
        let folded = "010 01100100 01 1 001 01 1 0001 001 0101001";
        assert_eq!(r.decode(&octets(&format!("{folded} 0000 1")), 1), [100, 101, 100, 102, 100, 100, 103, 100, 100, 100, 100, 100, 100, 100, 100, 100]);
        // a line of zeros but for the first sample: the rest of the segment
        assert_eq!(r.decode(&octets("0000 00000111 00001"), 1), [7; 16]);
        // pairs: (·, 1) is 1·2/2 + 1 = 2, (0, 0) is 0, (1, 0) is 1, (1, 1) is 4; then samples as they are, folded
        let pairs = "0001 11111110 001 1 01 00001";
        assert_eq!(r.decode(&octets(&format!("{pairs} 111 00000001 {}", "00000000".repeat(7))), 1), [254, 253, 253, 253, 252, 252, 251, 250, 249, 249, 249, 249, 249, 249, 249, 249]);
        // 254 has room for 1 either way: folded 3 is one further, 2 down
        assert_eq!(r.decode(&octets(&format!("111 11111110 00000011 {} 0000 1", "00000000".repeat(6))), 1)[..3], [254, 252, 252]);
        // broken off in the second line
        assert_eq!(r.decode(&octets(&format!("{folded} 0000 1 010 0110")), 2).len(), 16);
        // a run of blocks past the end of the line
        assert!(r.decode(&octets("0000 00000111 0001"), 1).is_empty());
    }

    #[test]
    fn what_is_coded_reads_back() {
        let mut g = crate::voice::Lcg(4);
        for (bits, block, line, spread) in [(8, 16, 5424, 0.0), (8, 16, 1000, 3.0), (8, 16, 2712, 30.0), (8, 8, 77, 1.0), (8, 32, 500, 300.0), (6, 16, 640, 4.0), (8, 10, 1001, 9.0)] {
            let r = Rice { bits, block, line };
            let top = (1 << bits) - 1;
            // stretches of the same, small steps and wild ones
            let samples: Vec<u8> = (0..4 * line).scan(60f32, |v, i| {
                if i / 700 % 3 > 0 {
                    *v = (*v + spread * g.next() * if i / 90 % 5 == 0 { 4.0 } else { 0.7 }).clamp(0.0, top as f32);
                }
                Some(*v as u8)
            }).collect();
            assert_eq!(r.decode(&r.encode(&samples), 4), samples, "{bits} bits, blocks of {block}, spread {spread}");
        }
        let r = Rice { bits: 8, block: 16, line: 5424 };
        assert!(r.encode(&[0; 5424 * 3]).len() < 40);
    }

    #[test]
    fn nonsense_gives_nothing_and_no_harm() {
        let mut g = crate::voice::Lcg(8);
        for _ in 0..200 {
            let junk: Vec<u8> = (0..600).map(|_| ((g.next() + 0.5) * 255.9) as u8).collect();
            let r = Rice { bits: 8, block: 16, line: 1000 };
            assert!(r.decode(&junk, 3).len() % 1000 == 0);
        }
        assert!(Rice { bits: 12, block: 16, line: 100 }.decode(&[0; 50], 1).is_empty());
        assert!(Rice { bits: 8, block: 0, line: 100 }.decode(&[0; 50], 1).is_empty());
    }
}
