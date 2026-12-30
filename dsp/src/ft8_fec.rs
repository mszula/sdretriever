//! The code of FT8 and FT4: 77 bits of a message, a CRC of 14 and 83 parity bits, together a word of an LDPC code. After
//! Franke, Somerville and Taylor, "The FT4 and FT8 Communication Protocols" (QEX, July 2020) and the generator matrix
//! that goes with it. The sparse checks a decoder needs are the 83 lightest words of its dual code: they were found from
//! the generator, and that each bit comes in exactly three of them says that the generator is copied right.
//!
//! JS8 has words as long and another code (`js8.rs`), so what differs is in a description.

use std::sync::LazyLock;

use crate::osd::{self, Row};

pub const MESSAGE: usize = 77;
/// The message with its CRC.
const INFO: usize = 91;
pub const WORD: usize = 174;
const CHECKS: usize = WORD - INFO;
/// No bit there: a check has five to seven.
pub const N: u8 = 255;

/// Bits of a word that add up to zero.
pub type Sum = [u8; 7];

pub struct Code {
    /// So many bits of a message, then its CRC, together from `at` on in a word; the others are parity bits.
    message: usize,
    at: usize,
    sums: &'static [Sum],
    crc: fn(&[u8]) -> u16,
    /// The word of each bit of the message and its CRC alone.
    rows: Vec<Row>,
}

pub static FT8: LazyLock<Code> = LazyLock::new(|| {
    let row = |k: usize| {
        let mut r = Row::default();
        osd::set(&mut r, k);
        GENERATOR.iter().enumerate().filter(|(_, g)| *g >> (91 - k) & 1 == 1).for_each(|(p, _)| osd::set(&mut r, INFO + p));
        r
    };
    Code { message: MESSAGE, at: 0, sums: &SUMS, crc, rows: (0..INFO).map(row).collect() }
});

/// Which bits of the message and its CRC each parity bit adds up, the first bit the highest of 92, the last of them empty.
const GENERATOR: [u128; CHECKS] = [
    0x8329ce11bf31eaf509f27fc, 0x761c264e25c259335493132, 0xdc265902fb277c6410a1bdc, 0x1b3f417858cd2dd33ec7f62,
    0x09fda4fee04195fd034783a, 0x077cccc11b8873ed5c3d48a, 0x29b62afe3ca036f4fe1a9da, 0x6054faf5f35d96d3b0c8c3e,
    0xe20798e4310eed27884ae90, 0x775c9c08e80e26ddae56318, 0xb0b811028c2bf997213487c, 0x18a0c9231fc60adf5c5ea32,
    0x76471e8302a0721e01b12b8, 0xffbccb80ca8341fafb47b2e, 0x66a72a158f9325a2bf67170, 0xc4243689fe85b1c51363a18,
    0x0dff739414d1a1b34b1c270, 0x15b48830636c8b99894972e, 0x29a89c0d3de81d665489b0e, 0x4f126f37fa51cbe61bd6b94,
    0x99c47239d0d97d3c84e0940, 0x1919b75119765621bb4f1e8, 0x09db12d731faee0b86df6b8, 0x488fc33df43fbdeea4eafb4,
    0x827423ee40b675f756eb5fe, 0xabe197c484cb74757144a9a, 0x2b500e4bc0ec5a6d2bdbdd0, 0xc474aa53d70218761669360,
    0x8eba1a13db3390bd6718cec, 0x753844673a27782cc42012e, 0x06ff83a145c37035a5c1268, 0x3b37417858cc2dd33ec3f62,
    0x9a4a5a28ee17ca9c324842c, 0xbc29f465309c977e89610a4, 0x2663ae6ddf8b5ce2bb29488, 0x46f231efe457034c1814418,
    0x3fb2ce85abe9b0c72e06fbe, 0xde87481f282c153971a0a2e, 0xfcd7ccf23c69fa99bba1412, 0xf0261447e9490ca8e474cec,
    0x4410115818196f95cdd7012, 0x088fc31df4bfbde2a4eafb4, 0xb8fef1b6307729fb0a078c0, 0x5afea7acccb77bbc9d99a90,
    0x49a7016ac653f65ecdc9076, 0x1944d085be4e7da8d6cc7d0, 0x251f62adc4032f0ee714002, 0x56471f8702a0721e00b12b8,
    0x2b8e4923f2dd51e2d537fa0, 0x6b550a40a66f4755de95c26, 0xa18ad28d4e27fe92a4f6c84, 0x10c2e586388cb82a3d80758,
    0xef34a41817ee02133db2eb0, 0x7e9c0c54325a9c15836e000, 0x3693e572d1fde4cdf079e86, 0xbfb2cec5abe1b0c72e07fbe,
    0x7ee18230c583cccc57d4b08, 0xa066cb2fedafc9f52664126, 0xbb23725abc47cc5f4cc4cd2, 0xded9dba3bee40c59b5609b4,
    0xd9a7016ac653e6decdc9036, 0x9ad46aed5f707f280ab5fc4, 0xe5921c77822587316d7d3c2, 0x4f14da8242a8b86dca73352,
    0x8b8b507ad467d4441df770e, 0x22831c9cf1169467ad04b68, 0x213b838fe2ae54c38ee7180, 0x5d926b6dd71f085181a4e12,
    0x66ab79d4b29ee6e69509e56, 0x958148682d748a38dd68baa, 0xb8ce020cf069c32a723ab14, 0xf4331d6d461607e95752746,
    0x6da23ba424b9596133cf9c8, 0xa636bcbc7b30c5fbeae67fe, 0x5cb0d86a07df654a9089a20, 0xf11f106848780fc9ecdd80a,
    0x1fbb5364fb8d2c9d730d5ba, 0xfcb86bc70a50c9d02a5d034, 0xa534433029eac15f322e34c, 0xc989d9c7c3d3b8c55d75130,
    0x7bb38b2f0186d46643ae962, 0x2644ebadeb44b9467d1f42c, 0x608cc857594bfbb55d69600,
];

const SUMS: [Sum; CHECKS] = [
    [0, 3, 51, 56, 85, 135, 151], [0, 25, 44, 79, 127, 146, N], [0, 32, 71, 105, 106, 156, N],
    [1, 26, 40, 60, 61, 114, 132], [1, 47, 73, 112, 127, 159, N], [1, 53, 85, 100, 134, 163, N],
    [2, 12, 47, 77, 94, 122, N], [2, 23, 29, 71, 103, 138, N], [2, 43, 79, 123, 126, 168, N],
    [3, 28, 67, 119, 133, 172, N], [3, 30, 58, 90, 91, 95, 152], [4, 31, 59, 92, 114, 145, N],
    [4, 33, 64, 77, 97, 106, 153], [4, 38, 74, 101, 135, 166, N], [5, 23, 60, 93, 121, 150, N],
    [5, 31, 63, 96, 125, 137, N], [5, 32, 84, 107, 115, 155, N], [6, 32, 61, 94, 95, 142, N],
    [6, 48, 57, 89, 99, 104, 167], [6, 49, 80, 98, 131, 172, N], [7, 24, 62, 82, 92, 95, 147],
    [7, 39, 69, 81, 103, 113, 144], [7, 45, 70, 111, 118, 165, N], [8, 34, 65, 98, 138, 145, N],
    [8, 39, 89, 105, 133, 150, N], [8, 53, 62, 130, 146, 154, N], [9, 35, 66, 99, 106, 125, N],
    [9, 43, 81, 90, 110, 143, 148], [9, 52, 65, 83, 111, 127, 164], [10, 36, 66, 86, 100, 138, 157],
    [10, 43, 74, 109, 120, 165, N], [10, 48, 87, 91, 141, 156, N], [11, 37, 67, 101, 104, 154, N],
    [11, 42, 65, 88, 96, 134, 158], [11, 49, 60, 117, 118, 143, N], [12, 38, 68, 102, 148, 161, N],
    [12, 50, 63, 113, 117, 156, N], [13, 29, 82, 112, 124, 169, N], [13, 30, 78, 97, 131, 163, N],
    [13, 40, 70, 87, 101, 122, 155], [14, 41, 58, 105, 122, 158, N], [14, 55, 86, 107, 118, 170, N],
    [14, 57, 59, 73, 110, 149, 162], [15, 38, 61, 111, 133, 157, N], [15, 42, 72, 107, 140, 159, N],
    [15, 46, 75, 129, 136, 153, N], [16, 26, 88, 102, 115, 152, N], [16, 36, 73, 80, 108, 130, 153],
    [16, 41, 74, 128, 169, 171, N], [17, 35, 75, 88, 112, 113, 142], [17, 41, 78, 143, 145, 151, N],
    [17, 48, 54, 123, 140, 166, N], [18, 34, 58, 72, 109, 124, 160], [18, 37, 76, 103, 115, 162, N],
    [18, 45, 80, 116, 134, 166, N], [19, 35, 62, 93, 135, 160, N], [19, 45, 64, 79, 119, 139, 169],
    [19, 46, 69, 91, 137, 164, N], [20, 36, 72, 137, 151, 168, N], [20, 44, 77, 82, 116, 120, 150],
    [20, 53, 76, 99, 139, 170, N], [21, 46, 57, 117, 126, 163, N], [21, 52, 67, 108, 120, 173, N],
    [21, 56, 84, 92, 139, 158, N], [22, 33, 70, 93, 126, 152, N], [22, 42, 78, 119, 130, 144, N],
    [22, 54, 66, 94, 171, 173, N], [23, 51, 75, 128, 147, 148, N], [24, 37, 64, 98, 121, 159, N],
    [24, 52, 68, 89, 100, 129, 155], [25, 40, 76, 108, 140, 147, N], [25, 50, 55, 90, 121, 136, 167],
    [26, 39, 55, 123, 124, 125, N], [27, 28, 83, 87, 116, 142, 149], [27, 31, 71, 102, 131, 165, N],
    [27, 47, 69, 84, 104, 128, 157], [28, 33, 86, 96, 146, 161, N], [29, 49, 59, 85, 136, 141, 161],
    [30, 68, 132, 149, 154, 168, N], [34, 81, 132, 141, 170, 173, N], [44, 54, 63, 110, 129, 160, 172],
    [50, 56, 97, 162, 164, 171, N], [51, 83, 109, 114, 144, 167, N],
];

/// x^14 + x^13 + x^10 + x^9 + x^8 + x^6 + x^4 + x^2 + x + 1, without its first term.
const CRC: u16 = 0x2757;

/// Over the message and five zeros after it.
fn crc(message: &[u8]) -> u16 {
    let bits = message.iter().copied().chain(std::iter::repeat_n(0, 82 - MESSAGE));
    // the remainder of the bits and 14 zeros
    bits.fold(0, |r, b| {
        let top = (r >> 13) as u8 & 1 ^ b;
        (r << 1 ^ if top == 1 { CRC } else { 0 }) & 0x3fff
    })
}

impl Code {
    /// A code whose parity bits come first, from its checks alone.
    pub fn parity_first(message: usize, sums: &'static [Sum], crc: fn(&[u8]) -> u16) -> Self {
        let mut checks: Vec<Row> = sums
            .iter()
            .map(|s| {
                let mut r = Row::default();
                s.iter().filter(|&&k| k != N).for_each(|&k| osd::set(&mut r, k as usize));
                r
            })
            .collect();
        // each check with one parity bit of its own
        for p in 0..checks.len() {
            let own = (p..checks.len()).find(|&i| osd::has(&checks[i], p)).expect("the parity bits follow from the others");
            checks.swap(p, own);
            let row = checks[p];
            checks.iter_mut().enumerate().filter(|(i, r)| *i != p && osd::has(r, p)).for_each(|(_, r)| osd::flip(r, &row));
        }
        let row = |k: usize| {
            let mut r = Row::default();
            osd::set(&mut r, k);
            checks.iter().enumerate().filter(|(_, c)| osd::has(c, k)).for_each(|(p, _)| osd::set(&mut r, p));
            r
        };
        Self { message, at: sums.len(), sums, crc, rows: (sums.len()..WORD).map(row).collect() }
    }

    fn info(&self) -> usize {
        self.rows.len()
    }

    /// The whole word of a message.
    pub fn encode(&self, message: &[u8]) -> [u8; WORD] {
        let c = (self.crc)(&message[..self.message]);
        let crc = (self.message..self.info()).map(|k| (c >> (self.info() - 1 - k)) as u8 & 1);
        self.word(&message[..self.message].iter().copied().chain(crc).collect::<Vec<_>>())
    }

    /// The word of a message that has its CRC.
    pub fn word(&self, info: &[u8]) -> [u8; WORD] {
        let mut w = Row::default();
        self.rows.iter().zip(info).filter(|&(_, &b)| b == 1).for_each(|(r, _)| osd::flip(&mut w, r));
        std::array::from_fn(|k| osd::has(&w, k) as u8)
    }

    /// A message whose CRC holds. One of zeros alone holds, too, and is nobody's.
    fn checked(&self, word: &[u8; WORD]) -> Option<Vec<u8>> {
        let (m, c) = word[self.at..][..self.info()].split_at(self.message);
        let c = c.iter().fold(0u16, |a, &b| a << 1 | b as u16);
        (c == (self.crc)(m) && m.contains(&1)).then(|| m.to_vec())
    }

    /// `soft` is how sure each bit is, a natural logarithm of odds, positive for 0. By belief propagation.
    pub fn decode(&self, soft: &[f32; WORD]) -> Option<Vec<u8>> {
        /// More doesn't help: what isn't there by then goes round in circles.
        const ROUNDS: usize = 30;
        let n = |s: &Sum| s.iter().take_while(|&&k| k != N).count();
        let mut to_check: Vec<[f32; 7]> = self.sums.iter().map(|s| std::array::from_fn(|j| if s[j] == N { 0.0 } else { soft[s[j] as usize] })).collect();
        let mut said = vec![[0f32; 7]; self.sums.len()];
        let mut best = self.sums.len();
        let mut stuck = 0;
        for _ in 0..ROUNDS {
            // what the other bits of a check say about each
            let mut sum = *soft;
            for ((said, row), s) in said.iter_mut().zip(&to_check).zip(self.sums) {
                let n = n(s);
                let t: [f32; 7] = std::array::from_fn(|j| if j < n { (row[j] / 2.0).clamp(-9.0, 9.0).tanh() } else { 1.0 });
                for j in 0..n {
                    let others: f32 = (0..n).filter(|&k| k != j).map(|k| t[k]).product();
                    said[j] = 2.0 * others.clamp(-0.999_999, 0.999_999).atanh();
                    sum[s[j] as usize] += said[j];
                }
            }
            let word: [u8; WORD] = std::array::from_fn(|k| (sum[k] < 0.0) as u8);
            let wrong = self.sums.iter().filter(|s| s[..n(s)].iter().fold(0, |a, &k| a ^ word[k as usize]) == 1).count();
            if wrong == 0 {
                return self.checked(&word);
            }
            stuck = if wrong < best { 0 } else { stuck + 1 };
            best = best.min(wrong);
            if stuck > 5 && best > 15 {
                return None;
            }
            for ((row, said), s) in to_check.iter_mut().zip(&said).zip(self.sums) {
                (0..n(s)).for_each(|j| row[j] = sum[s[j] as usize] - said[j]);
            }
        }
        None
    }

    /// The word nearest to what was heard, for those that the other way doesn't find. There is one near anything, so it has
    /// to be `near` enough as well.
    pub fn decode_hard(&self, soft: &[f32; WORD], near: f32) -> Option<Vec<u8>> {
        let (word, _) = osd::nearest(soft, self.rows.clone(), 2, near)?;
        self.checked(&std::array::from_fn(|k| osd::has(&word, k) as u8))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(seed: u32) -> [u8; MESSAGE] {
        let mut r = seed;
        std::array::from_fn(|_| {
            r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (r >> 24) as u8 & 1
        })
    }

    /// Words sent over noise: +1 or -1 with noise of `sigma`, and how sure each bit is then.
    fn over_noise(word: &[u8; WORD], sigma: f32, r: &mut u32) -> [f32; WORD] {
        let mut uniform = || {
            *r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((*r >> 8) as f32 + 0.5) / 16_777_216.0
        };
        std::array::from_fn(|k| {
            let noise = (-2.0 * uniform().ln()).sqrt() * (std::f32::consts::TAU * uniform()).cos();
            let x = if word[k] == 1 { -1.0 } else { 1.0 } + sigma * noise;
            2.0 * x / (sigma * sigma)
        })
    }

    #[test]
    fn the_checks_are_those_of_the_generator() {
        for seed in 0..50 {
            let w = FT8.encode(&message(seed));
            assert!(SUMS.iter().all(|s| s.iter().filter(|&&k| k != N).fold(0, |a, &k| a ^ w[k as usize]) == 0));
        }
        let mut times = [0; WORD];
        SUMS.iter().flatten().filter(|&&k| k != N).for_each(|&k| times[k as usize] += 1);
        assert!(times.iter().all(|&n| n == 3));
    }

    #[test]
    fn words_come_out_of_noise() {
        let mut r = 7;
        let (mut plain, mut hard) = (0, 0);
        for seed in 0..60 {
            let m = message(seed);
            let soft = over_noise(&FT8.encode(&m), 0.78, &mut r);
            plain += (FT8.decode(&soft).as_deref() == Some(&m[..])) as u32;
            hard += (FT8.decode_hard(&soft, 0.2).as_deref() == Some(&m[..])) as u32;
            // near a codeword nothing else is found, and with noise a little stronger never something wrong
            let worse = over_noise(&FT8.encode(&m), 0.95, &mut r);
            assert!([FT8.decode(&worse), FT8.decode_hard(&worse, 0.2)].into_iter().all(|d| d.is_none_or(|d| d == m)), "{seed}");
        }
        println!("{plain} and {hard} of 60");
        assert!(plain > 40 && hard > 40);
    }

    #[test]
    fn a_wrong_bit_breaks_the_crc() {
        let m = message(3);
        let mut w = FT8.encode(&m);
        assert_eq!(FT8.checked(&w), Some(m.to_vec()));
        w[40] ^= 1;
        assert_eq!(FT8.checked(&w), None);
        assert_eq!(FT8.checked(&[0; WORD]), None);
    }
}
