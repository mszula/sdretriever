//! Bluetooth LE's long-range radio, the LE Coded PHY (Bluetooth Core 5.4, volume 6 part B 2.2 and 3.3): 1 Msym/s of
//! GFSK like the ordinary one, but every bit goes through a rate 1/2 convolutional code (K = 4), and with S = 8 each
//! coded bit is four symbols, 0011 or 1100. The preamble, the access address and two bits that say which of the two the
//! rest uses always come that way.
//!
//! Such a packet is meant to be read where the signal is as weak as the noise, and a frequency discriminator gives up
//! long before. So the symbols are taken as phase steps of a quarter turn (h = 0.5) and unwound: what is left is one
//! sample a symbol, plus or minus one. Of the four symbols of a coded bit the second and the fourth are always plus:
//! they show the carrier's phase, and the first and the third, always opposite, the bit.

use rustfft::num_complex::Complex32;

use crate::ble::{crc_ok, whitening};
use crate::voice::{conv_encode, viterbi};

/// 1 + x + x² + x³ and 1 + x² + x³, bit i being the input i steps ago.
const CODE: [u32; 2] = [0b1111, 0b1101];
const MEMORY: usize = 3;
/// Coded bits, of four symbols each: the preamble (00111100 ten times) and the access address.
const PREAMBLE: usize = 20;
const KNOWN: usize = PREAMBLE + 64;
/// The indicator of the coding and the tail of the first block.
const INDICATOR: usize = 10;
/// Samples a symbol after the matched filter.
const SPS: usize = 2;
/// Bluetooth's band, near enough to turn an error of the carrier into one of the symbols' rate.
const BAND_HZ: f64 = 2.44e9;

/// How much alike the signal is one period of the preamble later, at least.
const REPEATS: f32 = 0.3;
/// The share of the signal's power that the known start has to explain. Noise reaches 0.02.
const ALIKE: f32 = 0.15;

#[derive(Clone, Debug)]
pub struct Frame {
    /// Samples (at 4 MS/s) from the start to the packet's first symbol and to its end.
    pub start: usize,
    pub end: usize,
    pub channel: u8,
    /// S = 8, not 2.
    pub eight: bool,
    pub bytes: Vec<u8>,
    pub offset_hz: f32,
}

/// The access address, the low bit first.
fn access_address() -> Vec<u8> {
    (0..32).map(|i| (crate::ble::AA >> i & 1) as u8).collect()
}

/// Packets in a channel's samples (at 4 MS/s, brought to zero) that pass their CRC with the whitening of one of
/// `channels`.
pub fn frames(y: &[Complex32], channels: &[u8]) -> Vec<Frame> {
    let x = matched(y);
    let known: Vec<u8> = (0..PREAMBLE).map(|i| (i % 2) as u8).chain(conv_encode(&access_address(), CODE)).collect();
    let mut out: Vec<Frame> = Vec::new();
    let mut free = 0;
    for at in repeats(&x) {
        if at < free {
            continue;
        }
        let Some((start, turn)) = sync(&x, at, &known) else { continue };
        if (start as usize) < free {
            continue;
        }
        if let Some((channel, eight, bytes, symbols)) = read(&x, start, turn, channels) {
            free = start as usize + SPS * symbols;
            let start = (start.max(0.0) * (4 / SPS) as f64) as usize;
            out.push(Frame { start, end: (start + 4 * symbols).min(y.len()), channel, eight, bytes, offset_hz: (turn * 1e6 / std::f64::consts::TAU) as f32 });
        }
    }
    out
}

/// Two samples a symbol, sample k at the input's 2k, through half a cosine over two symbols: close to the pulse a phase
/// step makes.
fn matched(y: &[Complex32]) -> Vec<Complex32> {
    let pulse = [0, 1, 2, 3].map(|i| (std::f32::consts::PI * i as f32 / 8.0).cos());
    let gain = 1.0 / (2.0 * pulse.iter().sum::<f32>() - pulse[0]);
    let [a, b, c, d] = pulse.map(|v| v * gain);
    let padded: Vec<Complex32> = [Complex32::default(); 3].iter().chain(y).chain(&[Complex32::default(); 3]).copied().collect();
    padded.windows(7).step_by(4 / SPS).map(|w| w[3] * a + (w[2] + w[4]) * b + (w[1] + w[5]) * c + (w[0] + w[6]) * d).collect()
}

/// Where the preamble may start, to four symbols: the signal is alike 8 µs later and not 4 µs later, as a bare carrier
/// would be.
fn repeats(x: &[Complex32]) -> Vec<usize> {
    const STEP: usize = 4 * SPS;
    /// Steps that are looked at together: all but the last period of the preamble.
    const OVER: usize = PREAMBLE - 2;
    // over each step the product with what comes 8 µs later and 4 µs later, and the power
    let sums: Vec<[f32; 5]> = (0..(x.len() / STEP).saturating_sub(2))
        .map(|i| {
            let (now, near, far) = (&x[i * STEP..][..STEP], &x[(i + 1) * STEP..][..STEP], &x[(i + 2) * STEP..][..STEP]);
            let mut s = [0f32; 5];
            for ((a, b), c) in now.iter().zip(near).zip(far) {
                let (n, f) = (b * a.conj(), c * a.conj());
                s = [s[0] + f.re, s[1] + f.im, s[2] + n.re, s[3] + n.im, s[4] + a.norm_sqr()];
            }
            s
        })
        .collect();
    let mut out = Vec::new();
    // the best place within half a preamble of the first one that passes: (that one, the best, its score)
    let mut best: Option<(usize, usize, f32)> = None;
    for (n, w) in sums.windows(OVER).enumerate() {
        let s = w.iter().fold([0f32; 5], |s, v| [s[0] + v[0], s[1] + v[1], s[2] + v[2], s[3] + v[3], s[4] + v[4]]);
        let score = (s[0].hypot(s[1]) - s[2].hypot(s[3])) / s[4].max(1e-20);
        if score > REPEATS && best.is_none_or(|b| score > b.2) {
            best = Some((best.map_or(n, |b| b.0), n, score));
        }
        if let Some((_, at, _)) = best.filter(|b| n >= b.0 + OVER / 2) {
            out.push(at * STEP);
            best = None;
        }
    }
    out.extend(best.map(|b| b.1 * STEP));
    out
}

/// A signal's value between its samples (a cubic through the four around).
fn between(x: &[Complex32], t: f64) -> Complex32 {
    let k = t.floor();
    let a = (t - k) as f32;
    let k = k as usize;
    if t < 1.0 || k + 2 >= x.len() {
        return Complex32::default();
    }
    let (p, q, r, s) = (x[k - 1], x[k], x[k + 1], x[k + 2]);
    q + ((r - p) + ((p * 2.0 - q * 5.0 + r * 4.0 - s) + ((q - r) * 3.0 + s - p) * a) * a) * (0.5 * a)
}

/// What the four symbols of a coded bit are once their quarter turns are unwound.
fn signs(bit: u8) -> [f32; 4] {
    if bit == 1 { [1.0, 1.0, -1.0, 1.0] } else { [-1.0, 1.0, 1.0, 1.0] }
}

/// Multiplies by −j to the power of k.
fn unwound(v: Complex32, k: usize) -> Complex32 {
    match k % 4 {
        0 => v,
        1 => Complex32::new(v.im, -v.re),
        2 => -v,
        _ => Complex32::new(-v.im, v.re),
    }
}

/// The start of a packet near `at` whose access address is the advertisers', and the carrier's turn a symbol.
fn sync(x: &[Complex32], at: usize, known: &[u8]) -> Option<(f64, f64)> {
    const REACH: usize = 24 * SPS;
    // the signal over each coded bit's symbols, with their signs taken off; `turn` radians a symbol are undone too
    let parts = |n: usize| -> Option<Vec<Complex32>> {
        let x = x.get(n..=n + 4 * KNOWN * SPS)?;
        let part = |(i, &bit): (usize, &u8)| (0..4).map(|k| unwound(x[(4 * i + k + 1) * SPS], 4 * i + k + 1) * signs(bit)[k]).sum::<Complex32>();
        Some(known.iter().enumerate().map(part).collect())
    };
    let steps = |c: &[Complex32]| c.windows(2).map(|w| w[1] * w[0].conj()).sum::<Complex32>();
    let fits: Vec<(usize, f32, Complex32)> = (at.saturating_sub(REACH)..=at + REACH)
        .filter_map(|n| {
            let z = steps(&parts(n)?);
            Some((n, z.norm(), z))
        })
        .collect();
    let (i, &(n, top, z)) = fits.iter().enumerate().max_by(|a, b| a.1.1.total_cmp(&b.1.1))?;
    let power = x[n..n + 4 * KNOWN * SPS].iter().map(|v| v.norm_sqr()).sum::<f32>() / (4 * KNOWN * SPS) as f32;
    if top < ALIKE * power * 16.0 * (KNOWN - 1) as f32 {
        return None;
    }
    // the top between the samples
    let (a, b) = (if i > 0 { fits[i - 1].1 } else { top }, fits.get(i + 1).map_or(top, |f| f.1));
    let start = n as f64 + (0.5 * (a - b) / (a - 2.0 * top + b).min(-1e-9)).clamp(-0.5, 0.5) as f64;
    // the turn from one coded bit to the next, then the rest of it over eight of them
    let turn = z.arg() as f64 / 4.0;
    let c = parts(n)?;
    let still = |i: usize| c[i] * Complex32::from_polar(1.0, (-turn * 4.0 * i as f64) as f32);
    let groups: Vec<Complex32> = (0..KNOWN / 8).map(|g| (8 * g..8 * g + 8).map(still).sum()).collect();
    Some((start, turn + steps(&groups).arg() as f64 / 32.0))
}

/// Symbols of a packet, unwound and with the carrier's phase followed.
struct Symbols<'a> {
    x: &'a [Complex32],
    start: f64,
    step: f64,
    turn: f64,
    phase: f64,
    z: Vec<Complex32>,
    /// The carrier over the last four symbols, and how it turned from four to four since the turn was last put right.
    last: Complex32,
    moved: Complex32,
}

impl Symbols<'_> {
    fn next(&mut self) {
        let k = self.z.len() + 1;
        self.phase += self.turn;
        self.z.push(unwound(between(self.x, self.start + k as f64 * self.step), k) * Complex32::from_polar(1.0, -self.phase as f32));
    }

    /// Up to the `n`th symbol, of fours whose second and fourth show the phase.
    fn fours_to(&mut self, n: usize) {
        const BLOCK: usize = 64;
        while self.z.len() < n {
            let from = self.z.len();
            (0..4).for_each(|_| self.next());
            let pilot = self.z[from + 1] + self.z[from + 3];
            self.moved += pilot * self.last.conj();
            self.last = pilot;
            if self.z.len() % BLOCK == 0 {
                // a part of what is left: it is measured in noise
                self.turn += 0.25 * self.moved.arg() as f64 / 4.0;
                self.moved = Complex32::default();
            }
        }
    }

    /// Up to the `n`th symbol, each plus or minus the carrier: their squares show its phase, but for the sign.
    fn ones_to(&mut self, n: usize) {
        const BLOCK: usize = 48;
        while self.z.len() < n {
            let from = self.z.len();
            (0..BLOCK).for_each(|_| self.next());
            let off = 0.5 * self.z[from..].iter().map(|v| v * v).sum::<Complex32>().arg();
            self.z[from..].iter_mut().for_each(|v| *v *= Complex32::from_polar(1.0, -off));
            self.phase += off as f64;
            self.turn += 0.1 * off as f64 / BLOCK as f64;
        }
    }

    /// The coded bits `from..to` of four symbols each, above zero for a one.
    fn fours(&self, from: usize, to: usize) -> Vec<f32> {
        const AROUND: usize = 8;
        let pilot = |i: usize| self.z[4 * i + 1] + self.z[4 * i + 3];
        (from..to)
            .map(|i| {
                let carrier: Complex32 = (i.saturating_sub(AROUND)..=i + AROUND).take_while(|k| 4 * k + 3 < self.z.len()).map(pilot).sum();
                ((self.z[4 * i] - self.z[4 * i + 2]) * carrier.conj()).re / carrier.norm().max(1e-20)
            })
            .collect()
    }

    /// The symbols `from..to` as a bit each: a one when it has the sign of the one before, as sure as the less sure of
    /// the two.
    fn ones(&self, from: usize, to: usize) -> Vec<f32> {
        (from..to).map(|k| (self.z[k - 1].re, self.z[k].re)).map(|(a, b)| a.abs().min(b.abs()) * (a * b).signum()).collect()
    }
}

/// The packet that starts at sample `start`: the channel whose whitening it has, whether S is 8, the PDU, and its length
/// in symbols.
fn read(x: &[Complex32], start: f64, turn: f64, channels: &[u8]) -> Option<(u8, bool, Vec<u8>, usize)> {
    // one crystal makes both the carrier and the symbols
    let step = SPS as f64 / (1.0 + turn * 1e6 / std::f64::consts::TAU / BAND_HZ);
    let mut s = Symbols { x, start, step, turn, phase: 0.0, z: Vec::new(), last: Complex32::default(), moved: Complex32::default() };
    let head = KNOWN + INDICATOR;
    s.fours_to(4 * head);
    // the indicator goes on in the code after the access address: 00 for S = 8, 10 (as sent) for S = 2
    let soft = s.fours(KNOWN, head);
    let score = |indicator: [u8; 2]| {
        let bits = [&access_address()[..], &indicator, &[0; MEMORY]].concat();
        conv_encode(&bits, CODE)[64..].iter().zip(&soft).map(|(&b, v)| if b == 1 { *v } else { -v }).sum::<f32>()
    };
    let eight = score([0, 0]) >= score([1, 0]);
    let first = 4 * head;
    let per_bit = if eight { 8 } else { 2 };
    if !eight {
        // from here on the symbols themselves show the carrier; it goes on from where the last fours had it
        let carrier: Complex32 = s.z[first - 64..].chunks_exact(4).map(|g| g[1] + g[3]).sum();
        s.phase += carrier.arg() as f64;
        s.z[first - 1] *= Complex32::from_polar(1.0, -carrier.arg());
    }
    let mut coded = |bits: usize| -> Option<Vec<f32>> {
        let end = first + per_bit * bits;
        if start + (end + 1) as f64 * step > x.len() as f64 {
            return None;
        }
        if eight { s.fours_to(end) } else { s.ones_to(end) }
        Some(if eight { s.fours(head, head + 2 * bits) } else { s.ones(first, end) })
    };
    // the length is in the first two bytes, sure once the decoder has seen some bits more
    let header = viterbi(&coded(16 + 24)?, CODE, MEMORY as u32);
    for &channel in channels {
        let white = whitening(channel, 8 * (2 + 255 + 3));
        let len = (0..8).fold(0usize, |v, i| v | ((header[8 + i] ^ white[8 + i]) as usize) << i);
        let n = 16 + 8 * len + 24;
        let Some(soft) = coded(n + MEMORY) else { continue };
        let bits: Vec<u8> = viterbi(&soft, CODE, MEMORY as u32)[..n].iter().zip(&white).map(|(b, w)| b ^ w).collect();
        if crc_ok(&bits) {
            let bytes = bits[..n - 24].chunks(8).map(|c| c.iter().enumerate().fold(0u8, |v, (i, b)| v | b << i)).collect();
            return Some((channel, eight, bytes, first + per_bit * (n + MEMORY)));
        }
    }
    None
}

/// A packet's symbols as on air, from its PDU and CRC already whitened.
pub fn air(bits: &[u8], eight: bool) -> Vec<u8> {
    let four = |b: u8| if b == 1 { [1, 1, 0, 0] } else { [0, 0, 1, 1] };
    let tail = [0; MEMORY];
    let start = conv_encode(&[&access_address()[..], if eight { &[0, 0] } else { &[1, 0] }, &tail].concat(), CODE);
    let rest = conv_encode(&[bits, &tail].concat(), CODE);
    let mut out: Vec<u8> = (0..PREAMBLE).map(|i| (i % 2) as u8).chain(start).flat_map(four).collect();
    if eight { out.extend(rest.into_iter().flat_map(four)) } else { out.extend(rest) }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ble::{Outgoing, add_packet, channel_hz};
    use crate::ble_ext::Phy;
    use crate::voice::Lcg;

    fn bits(s: &str) -> Vec<u8> {
        s.bytes().filter(|b| *b != b' ').map(|b| b - b'0').collect()
    }

    /// A channel of its own at 4 MS/s with a packet 5 ms in, in noise `snr_db` under it over the 1 MHz a symbol a
    /// microsecond takes, from a transmitter whose clock is `ppm` fast.
    fn sent(eight: bool, bytes: usize, snr_db: f32, ppm: f64, seed: u64) -> (Vec<u8>, Vec<Complex32>) {
        let pdu: Vec<u8> = [0x47, bytes as u8].into_iter().chain((0..bytes).map(|i| (i * 73 + seed as usize) as u8)).collect();
        let mut x = vec![Complex32::default(); 4 * (10_000 + if eight { 400 + 64 * (bytes + 6) } else { 400 + 16 * (bytes + 6) })];
        add_packet(&mut x, 4e6, channel_hz(20), 5e-3, &Outgoing { channel: 20, pdu: &pdu, phy: Phy::Coded(eight), ppm, amp: 1.0 });
        // four times the noise of 1 MHz over the 4 MHz
        let sigma = 10f32.powf(-snr_db / 20.0) * 2f32.sqrt() * lcg_scale();
        let mut g = Lcg(seed);
        x.iter_mut().for_each(|v| *v += Complex32::new(g.next(), g.next()) * sigma);
        (pdu, x)
    }

    /// What makes a value of `Lcg` one of unit variance.
    fn lcg_scale() -> f32 {
        let mut g = Lcg(1);
        let v: f32 = (0..100_000).map(|_| g.next().powi(2)).sum::<f32>() / 1e5;
        1.0 / v.sqrt()
    }

    #[test]
    fn the_code_as_in_the_specification() {
        // Core 5.4, volume 6 part C 2.2: the access address, CI for S = 2 and the first tail, then a PDU's start
        let first = conv_encode(&[&access_address()[..], &[1, 0, 0, 0, 0]].concat(), CODE);
        assert_eq!(first[..64], bits("0011010111010010011110100101101110010000101111111000101010001111"));
        let coded = conv_encode(&bits("0000000011000000010000100011001010100010"), CODE);
        assert_eq!(coded, bits("00000000000000001101010011000000001110111100111011111101010000100001000111111110"));
        // ten times 00111100, and the first bit of the access address is a zero, coded 00
        assert_eq!(air(&[0, 1], true)[..88], bits(&("00111100".repeat(10) + "00110011"))[..]);
        // the block with the access address is always S = 8: 80 + 256 + 16 + 24 symbols
        assert_eq!(air(&[0; 40], false).len(), 376 + 2 * 43);
        assert_eq!(air(&[0; 40], true).len(), 376 + 8 * 43);
    }

    #[test]
    fn both_codings_in_noise_off_frequency() {
        for (eight, snr) in [(true, 1.0), (false, 7.0)] {
            for (i, ppm) in [-40.0, 0.0, 25.0, 40.0].into_iter().enumerate() {
                let (pdu, x) = sent(eight, 37 + 40 * i, snr, ppm, 7 + i as u64);
                let got = frames(&x, &[20]);
                assert_eq!(got.len(), 1, "S = 8: {eight}, {ppm} ppm");
                assert_eq!((got[0].eight, &got[0].bytes), (eight, &pdu));
                assert!((got[0].start as f64 / 4e6 - 5e-3).abs() < 2e-6, "{}", got[0].start);
                assert!((got[0].offset_hz as f64 - ppm * channel_hz(20) * 1e-6).abs() < 3e3, "{} for {ppm} ppm", got[0].offset_hz);
            }
        }
    }

    /// How many of 40 packets of a drone's length are read at each level.
    #[test]
    #[ignore = "a measurement"]
    fn how_weak() {
        for ppm in [0.0, 20.0, 40.0] {
            for eight in [true, false] {
                let line: Vec<String> = (-6..=8)
                    .map(|snr| format!("{snr:+}: {}", (0..40).filter(|&i| frames(&sent(eight, 100, snr as f32, if i % 2 == 0 { ppm } else { -ppm }, 100 + i).1, &[20]).len() == 1).count()))
                    .collect();
                eprintln!("S = {}, {ppm} ppm, of 40 at each dB: {}", if eight { 8 } else { 2 }, line.join(", "));
            }
        }
    }

    #[test]
    fn noise_a_carrier_and_the_ordinary_radio_give_nothing() {
        let mut g = Lcg(3);
        let mut x: Vec<Complex32> = (0..4_000_000).map(|_| Complex32::new(g.next(), g.next())).collect();
        assert!(frames(&x, &[37, 38, 39]).is_empty());
        for (i, v) in x.iter_mut().enumerate() {
            *v = *v * 0.05 + Complex32::from_polar(1.0, i as f32 * 0.05);
        }
        assert!(frames(&x[..1_000_000], &[20]).is_empty());
        let mut x = vec![Complex32::default(); 400_000];
        for k in 0..50 {
            add_packet(&mut x, 4e6, channel_hz(20), k as f64 * 2e-3, &Outgoing { channel: 20, pdu: &[0x40, 6, 1, 2, 3, 4, 5, 6], phy: Phy::One, ppm: 5.0, amp: 1.0 });
        }
        assert!(frames(&x, &[20]).is_empty());
    }
}
