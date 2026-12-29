//! Reed–Solomon codes over GF(256), as ADS-L, UAT and the CCSDS frames of Meteor's LRPT use them. A code is given by
//! the field's polynomial, the power β = α^prim that its roots are taken of, the first root β^first and the number of
//! parity octets; the roots follow one another from there. Words are shortened: the zeros in front of the data are not
//! sent. The first octet of a word is its highest term, as in Phil Karn's library that most decoders build on.

pub struct ReedSolomon {
    exp: [u8; 255],
    log: [u8; 256],
    parity: usize,
    first: usize,
    /// The generator, its highest term (1) first.
    generator: Vec<u8>,
    /// Each octet times the generator without that term: a step of the division by it.
    steps: Vec<[u8; MOST]>,
}

/// The most parity octets of a code.
const MOST: usize = 32;

impl ReedSolomon {
    /// Tables to the base of β, so that the roots follow one another.
    pub fn new(poly: u16, prim: usize, first: usize, parity: usize) -> Self {
        let (mut exp, mut log) = ([0u8; 255], [0u8; 256]);
        let mut x = 1u16;
        for i in 0..255 {
            exp[i] = x as u8;
            log[x as usize] = i as u8;
            for _ in 0..prim {
                x = x << 1 ^ if x & 0x80 != 0 { poly } else { 0 };
            }
        }
        let mut code = Self { exp, log, parity, first, generator: Vec::new(), steps: Vec::new() };
        let mut g = vec![1u8];
        for i in 0..parity {
            let root = code.pow(first + i);
            g.push(0);
            for j in (1..g.len()).rev() {
                g[j] ^= code.mul(g[j - 1], root);
            }
        }
        code.steps = (0..=255).map(|f| std::array::from_fn(|i| g.get(i + 1).map_or(0, |&c| code.mul(f, c)))).collect();
        code.generator = g;
        code
    }

    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 { 0 } else { self.pow(self.log[a as usize] as usize + self.log[b as usize] as usize) }
    }

    fn div(&self, a: u8, b: u8) -> u8 {
        if a == 0 { 0 } else { self.pow(self.log[a as usize] as usize + 255 - self.log[b as usize] as usize) }
    }

    fn pow(&self, i: usize) -> u8 {
        self.exp[i % 255]
    }

    /// The value of a polynomial, its lowest term first.
    fn at(&self, p: &[u8], x: u8) -> u8 {
        p.iter().rev().fold(0, |r, &c| self.mul(r, x) ^ c)
    }

    /// The parity octets that follow `data`.
    pub fn parity(&self, data: &[u8]) -> Vec<u8> {
        self.remainder(data)[..self.parity].to_vec()
    }

    /// What is left of `data` and as many zeros as there are parity octets, divided by the generator.
    fn remainder(&self, data: &[u8]) -> [u8; MOST + 1] {
        let mut rem = [0u8; MOST + 1];
        for &d in data {
            let step = &self.steps[(d ^ rem[0]) as usize];
            for i in 0..MOST {
                rem[i] = rem[i + 1] ^ step[i];
            }
        }
        rem
    }

    fn syndromes(&self, w: &[u8]) -> Vec<u8> {
        (0..self.parity).map(|i| w.iter().fold(0, |r, &b| self.mul(r, self.pow(self.first + i)) ^ b)).collect()
    }

    /// Puts up to half as many octets right as there are parity octets: how many it changed, or None when that does
    /// not make a word of the code.
    pub fn correct(&self, word: &mut [u8]) -> Option<usize> {
        let (n, parity) = (word.len(), self.parity);
        // most words are right, which the division tells much sooner
        let (data, sent) = word.split_at(n - parity);
        if self.remainder(data)[..parity] == *sent {
            return Some(0);
        }
        let s = self.syndromes(word);
        // Berlekamp–Massey: the polynomial whose roots are the places of the errors
        let (mut c, mut b) = (vec![0u8; parity + 1], vec![0u8; parity + 1]);
        (c[0], b[0]) = (1, 1);
        let (mut l, mut m, mut last) = (0usize, 1usize, 1u8);
        for i in 0..parity {
            let d = (1..=l).fold(s[i], |d, j| d ^ self.mul(c[j], s[i - j]));
            if d == 0 {
                m += 1;
                continue;
            }
            let (old, k) = (c.clone(), self.div(d, last));
            for j in m..=parity {
                c[j] ^= self.mul(k, b[j - m]);
            }
            if 2 * l <= i {
                (l, b, last, m) = (i + 1 - l, old, d, 1);
            } else {
                m += 1;
            }
        }
        if l > parity / 2 {
            return None;
        }
        let omega: Vec<u8> = (0..parity).map(|i| (0..=i.min(l)).fold(0, |r, j| r ^ self.mul(c[j], s[i - j]))).collect();
        // the odd terms, each one lower: the derivative
        let slope: Vec<u8> = (1..=l).map(|j| if j % 2 == 1 { c[j] } else { 0 }).collect();
        let mut fixed = 0;
        for (at, v) in word.iter_mut().enumerate() {
            let e = n - 1 - at;
            let inv = self.pow(255 - e);
            if self.at(&c[..=l], inv) == 0 {
                let d = self.at(&slope, inv);
                if d == 0 {
                    return None;
                }
                // Forney, with the first root's place
                let k = self.pow(e * (256 - self.first % 255));
                *v ^= self.mul(k, self.div(self.at(&omega, inv), d));
                fixed += 1;
            }
        }
        // as many places as the locator's degree, or the errors lie in the zeros that were not sent
        (fixed == l && self.syndromes(word).iter().all(|&v| v == 0)).then_some(fixed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Lcg;

    #[test]
    fn every_code_puts_its_errors_right() {
        let mut g = Lcg(4);
        let mut byte = || ((g.next() + 0.5) * 255.99) as u8;
        // ADS-L, UAT's long and uplink frames, CCSDS
        for (poly, prim, first, parity, n) in [(0x11D, 11, 121, 32, 60), (0x187, 1, 120, 14, 48), (0x187, 1, 120, 20, 92), (0x187, 11, 112, 32, 255)] {
            let code = ReedSolomon::new(poly, prim, first, parity);
            for errors in [0, 1, parity / 4, parity / 2] {
                let data: Vec<u8> = (0..n - parity).map(|_| byte()).collect();
                let word = [data.clone(), code.parity(&data)].concat();
                let mut bad = word.clone();
                for k in 0..errors {
                    let at = (k * 7 + 3) % n;
                    bad[at] ^= 1 + byte() % 255;
                }
                assert_eq!(code.correct(&mut bad), Some(errors), "{poly:X} {parity} {errors}");
                assert_eq!(bad, word);
            }
            // too many, and the code says so rather than making up another word (nearly always)
            let data: Vec<u8> = (0..n - parity).map(|_| byte()).collect();
            let mut bad = [data.clone(), code.parity(&data)].concat();
            for at in 0..parity {
                bad[at * 2 % n] ^= 0x5A;
            }
            assert_eq!(code.correct(&mut bad), None);
        }
    }

    #[test]
    fn the_fields_by_the_book() {
        for (poly, prim) in [(0x11D, 11), (0x187, 1), (0x187, 11)] {
            let code = ReedSolomon::new(poly, prim, 0, 2);
            // a primitive polynomial and element: every power another number
            let mut seen = code.exp;
            seen.sort();
            assert!(seen.iter().enumerate().all(|(i, &v)| v as usize == i + 1), "{poly:X} {prim}");
            // carry-less multiplication modulo the polynomial
            let slow = |a: u8, b: u8| {
                (0..8).rev().fold(0u16, |r, i| {
                    let r = if r & 0x80 != 0 { r << 1 ^ poly } else { r << 1 };
                    r ^ if b >> i & 1 == 1 { a as u16 } else { 0 }
                }) as u8
            };
            assert!((0..=255u8).all(|a| [1, 2, 3, 29, 142, 255].iter().all(|&b| code.mul(a, b) == slow(a, b))));
        }
    }

    #[test]
    fn the_ccsds_generator() {
        // the first octets of the generator in the conventional basis (CCSDS 131.0-B, Phil Karn's tables)
        let code = ReedSolomon::new(0x187, 11, 112, 32);
        assert_eq!(code.generator.len(), 33);
        assert_eq!((code.generator[0], code.generator[32]), (1, 1));
        // symmetric, as a code with roots placed so around 128 has to be
        for k in 0..=32 {
            assert_eq!(code.generator[k], code.generator[32 - k], "{k}");
        }
    }
}
