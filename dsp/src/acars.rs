//! ACARS, the text messages of aircraft and their airlines (ARINC 618), and the VHF link that carried them before
//! VDL2 (vdl2.rs) and still does in much of the world: 131.55 MHz nearly everywhere, 131.525 and 131.725 MHz in
//! Europe and others between 129 and 137 MHz, all on the 25 kHz raster. AM with a subcarrier of 2400 bit/s MSK: a
//! bit equal to the one before is a period of 2400 Hz, a different one half a period of 1200 Hz. A message is a run
//! of ones, "+*", SYN SYN SOH, then 7-bit characters with odd parity, the least significant bit first, a CRC and a
//! DEL.

use std::f64::consts::PI;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::arinc622::{self, Atc};
use crate::filter::lowpass;
use crate::vdl2::crc_x25;

// ---------- the message ----------

/// One ACARS message (ARINC 618), whichever link carried it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Acars {
    pub mode: char,
    /// The aircraft's registration, e.g. ".SP-LWA" (leading dots pad it to 7).
    pub reg: String,
    pub label: String,
    pub block_id: char,
    pub flight: Option<String>,
    pub msg_num: Option<String>,
    pub text: String,
    /// What the text says when it is a message of air traffic services in hexadecimal digits.
    pub atc: Option<Atc>,
    pub crc_ok: bool,
}

/// Reads a message given as octets, from the mode (after SOH) to the closing DEL.
pub fn parse(b: &[u8]) -> Option<Acars> {
    let n = b.len();
    if n < 16 || b[n - 1] != 0x7F {
        return None;
    }
    let body = &b[..n - 1];
    // CRC-16/KERMIT over everything including the CRC leaves zero
    let crc_ok = crc_x25(body, 0) == 0;
    let t: Vec<u8> = body[..body.len() - 2].iter().map(|c| c & 0x7F).collect();
    let end = *t.last()?;
    if end != 0x03 && end != 0x17 {
        return None;
    }
    let t = &t[..t.len() - 1];
    let s = |x: &[u8]| -> String { x.iter().map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { ' ' }).collect() };
    let mode = t[0] as char;
    let reg = s(&t[1..8]);
    let label = s(&t[9..11]);
    let block_id = if t[11] == 0 { ' ' } else { t[11] as char };
    let mut rest = &t[12..];
    let (mut flight, mut msg_num) = (None, None);
    if rest.first() == Some(&0x02) {
        rest = &rest[1..];
        if block_id.is_ascii_digit() && rest.len() >= 10 {
            msg_num = Some(s(&rest[..4]));
            flight = Some(s(&rest[4..10]).trim().to_string());
            rest = &rest[10..];
        }
    }
    let text = s(rest).trim().to_string();
    // aircraft number their blocks with digits, ground stations with letters
    let atc = arinc622::parse(&text, block_id.is_ascii_digit());
    Some(Acars { mode, reg, label, block_id, flight, msg_num, text, atc, crc_ok })
}

fn odd(c: u8) -> u8 {
    if c.count_ones() % 2 == 0 { c | 0x80 } else { c }
}

/// The octets of a message from an aircraft, as `parse` takes them (for the synthetic transmitters).
pub fn downlink(reg: &str, label: &str, flight: &str, text: &str) -> Vec<u8> {
    octets(reg, label, '5', &format!("M01A{flight:<6}{text}"))
}

/// And of one to it: its block is a letter, and no flight or number goes before the text.
pub fn uplink(reg: &str, label: &str, block: char, text: &str) -> Vec<u8> {
    octets(reg, label, block, text)
}

fn octets(reg: &str, label: &str, block: char, text: &str) -> Vec<u8> {
    let m = format!("2{reg:.>7}\x15{label}{block}\x02{text}\x03");
    let mut m: Vec<u8> = m.bytes().map(odd).collect();
    let c = crc_x25(&m, 0);
    m.extend(c.to_le_bytes());
    m.push(0x7F);
    m
}

// ---------- the VHF link ----------

const BIT_RATE: f64 = 2400.0;
/// "+*", SYN SYN and SOH as they are sent, with their parity bits.
const SYNC: [u8; 5] = [0xAB, 0x2A, 0x16, 0x16, 0x01];
/// Characters after SOH at most: 13 of header, 220 of text and the end.
const MAX_LEN: usize = 250;
/// Channels sit on this raster, and the bank gives each this many samples a second.
const RASTER: f64 = 25e3;

/// Bits of octets, the least significant first.
fn bits(d: &[u8]) -> impl Iterator<Item = u8> + '_ {
    d.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1))
}

/// A message heard on a channel.
#[derive(Clone, Debug, Serialize)]
pub struct Message {
    /// When its synchronisation ended and the message itself began, seconds of stream.
    pub t: f64,
    pub channel_hz: f64,
    /// From the aircraft (else to it).
    pub down: bool,
    pub acars: Acars,
}

enum Read {
    /// The message goes on past what has arrived.
    More,
    Nothing,
    /// The message, and where it ends.
    Whole(Acars, f64),
}

/// Reads messages from one channel's envelope.
struct Demod {
    /// Samples a second, and a bit.
    rate: f64,
    sps: f64,
    pulse: Vec<f32>,
    /// The envelope around 1800 Hz not yet covered by the matched filter, and the filter's output.
    raw: Vec<Complex32>,
    out: Vec<Complex32>,
    /// Samples taken in, and the number of the first in `out`.
    taken: u64,
    base: u64,
    /// Where in `out` the search goes on.
    next: usize,
}

impl Demod {
    fn new(rate: f64) -> Self {
        let sps = rate / BIT_RATE;
        // half a sine over two bits: MSK's pulse, and its spectrum is zero 1800 Hz away, where the carrier is
        let n = (2.0 * sps).round() as usize | 1;
        let pulse = (0..n).map(|i| (PI * (i as f64 - (n / 2) as f64) / (2.0 * sps)).cos().max(0.0) as f32).collect();
        Self { rate, sps, pulse, raw: Vec::new(), out: Vec::new(), taken: 0, base: 0, next: 0 }
    }

    /// New envelope samples; the messages they completed, with their time in seconds.
    fn push(&mut self, envelope: &[f32], last: bool) -> Vec<(f64, Acars)> {
        for &v in envelope {
            let phase = -2.0 * PI * (1800.0 * self.taken as f64 / self.rate).fract();
            self.raw.push(Complex32::from_polar(v, phase as f32));
            self.taken += 1;
        }
        let n = self.pulse.len();
        if self.raw.len() >= n {
            let done = self.raw.len() - n + 1;
            for i in 0..done {
                self.out.push(self.raw[i..i + n].iter().zip(&self.pulse).map(|(x, h)| x * h).sum());
            }
            self.raw.drain(..done);
        }
        let mut found = Vec::new();
        let span = (40.0 * self.sps) as usize + 2;
        // the timing the search steps over is a third of a bit, and refined where it finds something
        let step = ((self.sps / 3.5) as usize).max(1);
        while self.next + span < self.out.len() {
            if self.sync(self.next as f64).0 < 0.45 {
                self.next += step;
                continue;
            }
            let (at, score, theta) = (-8..=8)
                .map(|k| (self.next as f64 + k as f64 * self.sps / 16.0).max(0.0))
                .map(|at| (at, self.sync(at)))
                .map(|(at, (score, theta))| (at, score, theta))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            let read = if score > 0.55 { self.read(at + 40.0 * self.sps, theta) } else { Read::Nothing };
            match read {
                Read::More if !last => break,
                Read::Whole(a, end) => {
                    found.push(((self.base as f64 + at) / self.rate, a));
                    self.next = end as usize;
                }
                _ => self.next += step,
            }
        }
        // the search has passed these for good
        let drop = self.next.min(self.out.len()).saturating_sub(step + self.sps as usize);
        self.out.drain(..drop);
        self.next -= drop;
        self.base += drop as u64;
        found
    }

    fn at(&self, t: f64) -> Option<Complex32> {
        let (i, f) = (t as usize, t.fract() as f32);
        Some(self.out.get(i)? * (1.0 - f) + self.out.get(i + 1)? * f)
    }

    /// Bit `k`'s sample from `t0`: MSK turns a quarter with every bit, forward for a repeated one and back for a
    /// changed one, so that with a steady quarter a bit taken out what is left is the bit itself, as a sign.
    fn bit(&self, t0: f64, k: usize) -> Option<Complex32> {
        let v = self.at(t0 + k as f64 * self.sps)?;
        Some(match k % 4 {
            0 => v,
            1 => Complex32::new(v.im, -v.re),
            2 => -v,
            _ => Complex32::new(-v.im, v.re),
        })
    }

    /// How much of the energy is the 40 bits that open a message (0‥1), and their phase.
    fn sync(&self, t0: f64) -> (f32, f32) {
        let (mut c, mut e) = (Complex32::default(), 1e-20);
        for (k, b) in bits(&SYNC).enumerate() {
            let Some(v) = self.bit(t0, k) else { return (0.0, 0.0) };
            c += if b == 1 { v } else { -v };
            e += v.norm_sqr();
        }
        (c.norm_sqr() / (40.0 * e), c.arg())
    }

    /// The message whose first bit after SOH is at `t0`.
    fn read(&self, t0: f64, theta: f32) -> Read {
        let mut theta = theta as f64;
        let mut t = t0;
        let (mut soft, mut octets): (Vec<f32>, Vec<u8>) = (Vec::new(), Vec::new());
        let mut end = None;
        while octets.len() < MAX_LEN && end.is_none_or(|e| octets.len() < e) {
            let mut c = 0u8;
            for i in 0..8 {
                let k = soft.len();
                let Some(v) = self.at(t) else { return Read::More };
                let v = v * Complex32::from_polar(1.0, (-theta - PI / 2.0 * (k % 4) as f64) as f32);
                // the subcarrier and the bits come from one clock: what the phase drifts, the timing does too
                let d = 0.05 * (v.im * v.re.signum() / v.norm().max(1e-20)) as f64;
                theta += d;
                t += self.sps - d / (2.0 * PI * 1800.0) * self.rate;
                soft.push(v.re);
                c |= u8::from(v.re > 0.0) << i;
            }
            octets.push(c);
            // ETX or ETB closes the text; the CRC and a DEL follow
            if end.is_none() && octets.len() > 12 && matches!(c, 0x83 | 0x97) {
                end = Some(octets.len() + 3);
            }
            // noise soon breaks parity
            if end.is_none() && octets.len() >= 16 && octets.iter().filter(|c| c.count_ones() % 2 == 0).count() * 3 > octets.len() {
                return Read::Nothing;
            }
        }
        if end.is_none() {
            return Read::Nothing;
        }
        match self.repair(&mut octets, &soft) {
            Some(a) => Read::Whole(a, t),
            None => Read::Nothing,
        }
    }

    /// The message if its CRC is good, perhaps with some of its least certain bits turned over.
    fn repair(&self, octets: &mut [u8], soft: &[f32]) -> Option<Acars> {
        const WEAK: usize = 8;
        let n = octets.len();
        // the DEL is only a tail
        octets[n - 1] = 0x7F;
        if crc_x25(&octets[..n - 1], 0) == 0 {
            return parse(octets);
        }
        let mut order: Vec<usize> = (0..8 * (n - 1)).collect();
        order.sort_by(|&a, &b| soft[a].abs().total_cmp(&soft[b].abs()));
        let flips = &order[..WEAK.min(order.len())];
        for set in 1u32..1 << flips.len() {
            for (i, &k) in flips.iter().enumerate() {
                if set >> i & 1 == 1 {
                    octets[k / 8] ^= 1 << (k % 8);
                }
            }
            // so many tries would fool the CRC now and then, but not together with the parity of every character
            if octets[..n - 3].iter().all(|c| c.count_ones() % 2 == 1) && crc_x25(&octets[..n - 1], 0) == 0 {
                return parse(octets);
            }
            for (i, &k) in flips.iter().enumerate() {
                if set >> i & 1 == 1 {
                    octets[k / 8] ^= 1 << (k % 8);
                }
            }
        }
        None
    }
}

/// Splits a stream into every 25 kHz channel in it (a polyphase filter bank) and gives their envelopes.
struct Bank {
    m: usize,
    taps: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
    pending: Vec<Complex32>,
}

impl Bank {
    fn new(fs: f64) -> Self {
        let m = (fs / RASTER).round() as usize;
        // ±8 kHz: a channel's sidebands and a receiver some 40 ppm off; the next channel's start at 21 kHz
        let taps = lowpass(8 * m, 10e3, fs);
        Self { m, taps, fft: FftPlanner::new().plan_fft_forward(m), pending: Vec::new() }
    }

    /// Envelopes of the channels in `bins` (multiples of 25 kHz from the centre).
    fn push(&mut self, iq: &[Complex32], bins: &[i32], out: &mut [Vec<f32>]) {
        self.pending.extend_from_slice(iq);
        out.iter_mut().for_each(Vec::clear);
        let (m, n) = (self.m, self.taps.len());
        let mut buf = vec![Complex32::default(); m];
        let mut scratch = vec![Complex32::default(); self.fft.get_inplace_scratch_len()];
        let mut at = 0;
        while at + n <= self.pending.len() {
            buf.fill(Complex32::default());
            for (xs, hs) in self.pending[at..at + n].chunks_exact(m).zip(self.taps.chunks_exact(m)) {
                for ((b, x), h) in buf.iter_mut().zip(xs).zip(hs) {
                    *b += x * h;
                }
            }
            self.fft.process_with_scratch(&mut buf, &mut scratch);
            for (o, &k) in out.iter_mut().zip(bins) {
                o.push(buf[k.rem_euclid(m as i32) as usize].norm());
            }
            at += m;
        }
        self.pending.drain(..at);
    }
}

/// An aircraft that sent or was sent messages.
#[derive(Clone, Debug, Serialize)]
pub struct Aircraft {
    pub reg: String,
    pub flight: Option<String>,
    pub messages: u32,
    pub first_s: f64,
    pub last_s: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// All messages heard; `messages` keeps the last hundred.
    pub count: u32,
    pub channels_hz: Vec<f64>,
    pub aircraft: Vec<Aircraft>,
    pub messages: Vec<Message>,
}

impl Summary {
    pub fn add(&mut self, m: Message) {
        self.count += 1;
        if !self.channels_hz.contains(&m.channel_hz) {
            self.channels_hz.push(m.channel_hz);
            self.channels_hz.sort_by(f64::total_cmp);
        }
        let reg = m.acars.reg.trim_start_matches('.').trim().to_string();
        // ground stations also call everybody, without a registration
        if !reg.is_empty() {
            let i = self.aircraft.iter().position(|a| a.reg == reg).unwrap_or_else(|| {
                self.aircraft.push(Aircraft { reg, flight: None, messages: 0, first_s: m.t, last_s: m.t });
                self.aircraft.len() - 1
            });
            let a = &mut self.aircraft[i];
            a.messages += 1;
            a.last_s = m.t;
            if let Some(f) = m.acars.flight.as_ref().filter(|f| !f.is_empty()) {
                a.flight = Some(f.clone());
            }
        }
        self.messages.push(m);
        if self.messages.len() > 100 {
            self.messages.remove(0);
        }
    }
}

/// VHF ACARS on every channel of a stream: `fs` a multiple of 25 kHz, tuned to the channels' raster.
pub struct Listener {
    fs: f64,
    center_hz: f64,
    samples: u64,
    bins: Vec<i32>,
    bank: Bank,
    envelopes: Vec<Vec<f32>>,
    demods: Vec<Demod>,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, center_hz: f64) -> Self {
        // the edges of the stream fall off
        let edge = (0.45 * fs / RASTER) as i32;
        let bins: Vec<i32> = (-edge..=edge).collect();
        Self {
            fs,
            center_hz,
            samples: 0,
            bank: Bank::new(fs),
            envelopes: vec![Vec::new(); bins.len()],
            demods: bins.iter().map(|_| Demod::new(RASTER)).collect(),
            bins,
            summary: Summary::default(),
        }
    }

    /// New samples; returns how many messages they completed.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        self.bank.push(iq, &self.bins, &mut self.envelopes);
        let mut found = Vec::new();
        for ((d, e), &k) in self.demods.iter_mut().zip(&self.envelopes).zip(&self.bins) {
            let channel_hz = self.center_hz + k as f64 * RASTER;
            found.extend(d.push(e, false).into_iter().map(|(t, acars)| message(t, channel_hz, acars)));
        }
        found.sort_by(|a, b| a.t.total_cmp(&b.t));
        let n = found.len();
        found.into_iter().for_each(|m| self.summary.add(m));
        n
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }
}

fn message(t: f64, channel_hz: f64, acars: Acars) -> Message {
    Message { t, channel_hz, down: acars.block_id.is_ascii_digit(), acars }
}

/// Messages on the channel at `offset_hz` of a capture around `center_hz`.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64, offset_hz: f64) -> Option<Summary> {
    let mut am = crate::am::AmDemod::new(fs, offset_hz);
    let mut d = Demod::new(am.audio_rate);
    let mut envelope = am.envelope(iq);
    // room for the filter to run out of the last message
    envelope.extend(vec![0.0; d.pulse.len()]);
    let channel_hz = ((center_hz + offset_hz) / RASTER).round() * RASTER;
    let mut s = Summary::default();
    d.push(&envelope, true).into_iter().for_each(|(t, a)| s.add(message(t, channel_hz, a)));
    (s.count > 0).then_some(s)
}

/// Messages (start in seconds, channel's offset in Hz, octets from the mode to DEL) as a receiver at `fs` hears
/// them, for the tests and the demo.
pub fn synth_capture(sent: &[(f64, f64, Vec<u8>)], seconds: f64, fs: f64, freq_err_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut out = vec![Complex32::default(); (seconds * fs) as usize];
    for (start, offset, octets) in sent {
        let mut b = vec![1u8; 128];
        b.extend(bits(&SYNC).chain(bits(octets)));
        let mut audio = 0.0f64;
        let first = (start * fs) as usize;
        let n = (b.len() as f64 / BIT_RATE * fs) as usize;
        for i in 0..n {
            let k = (i as f64 / fs * BIT_RATE) as usize;
            let same = k == 0 || b[k] == b[k - 1];
            audio += 2.0 * PI * if same { 2400.0 } else { 1200.0 } / fs;
            if let Some(o) = out.get_mut(first + i) {
                let carrier = 2.0 * PI * ((offset + freq_err_hz) * i as f64 / fs).fract();
                *o += Complex32::from_polar(0.2 * (1.0 + 0.7 * audio.sin() as f32), carrier as f32);
            }
        }
    }
    let mut x = seed | 1;
    let mut uniform = || {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((x >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    };
    for v in out.iter_mut() {
        let (a, b) = (uniform(), uniform());
        *v += Complex32::from_polar(noise * (-a.ln()).sqrt(), 2.0 * std::f32::consts::PI * b);
    }
    out
}

/// The demo's messages in the window of `seconds` from `t0`: one every 1.1 s on one of two channels, `offsets` from
/// the centre.
pub fn demo_messages(t0: f64, seconds: f64, offsets: [f64; 2]) -> Vec<(f64, f64, Vec<u8>)> {
    let planes = [("EI-XYZ", "FR0815", "H1", "#DFB/PER/FUEL 9.8 ETA 1932"), ("G-ABCD", "BA0042", "80", "3701 POSRPT ALT 360 TEMP -54"), ("F-ZZZA", "AF1234", "QQ", "LFPG1204")];
    let first = (t0 / 1.1).ceil() as i64;
    (first..)
        .map(|k| (k, k as f64 * 1.1 - t0))
        .take_while(|(_, t)| t + 0.7 < seconds)
        .map(|(k, t)| {
            let (reg, flight, label, text) = planes[k as usize % planes.len()];
            // every fifth is for air traffic control
            let octets = if k % 5 == 4 {
                let (label, text) = arinc622::demo(k / 5, "G-ABCD", "BA0042", 51.4, -9.2);
                downlink("G-ABCD", label, "BA0042", &text)
            } else {
                downlink(reg, label, flight, text)
            };
            (t, offsets[k as usize % 2], octets)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_on_two_channels_of_a_wide_stream() {
        let text = "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789 ".repeat(3);
        let sent = [(0.1, 225e3, downlink("G-ABCD", "80", "BA0042", &text)), (0.3, -375e3, downlink("EI-XYZ", "H1", "FR0815", "SHORT"))];
        // the receiver 20 ppm off
        let iq = synth_capture(&sent, 1.2, 2e6, 2600.0, 0.15, 3);
        let mut l = Listener::new(2e6, 131.5e6);
        // in pieces, as they come from the radio
        let n: usize = iq.chunks(33_000).map(|c| l.push(c)).sum();
        assert_eq!(n, 2, "{:?}", l.summary);
        let m = l.summary.messages.iter().find(|m| m.acars.reg == ".G-ABCD").unwrap();
        assert_eq!((m.channel_hz, m.down, m.acars.flight.as_deref(), m.acars.text.as_str()), (131.725e6, true, Some("BA0042"), text.trim()));
        assert_eq!(l.summary.channels_hz, [131.125e6, 131.725e6]);
        assert_eq!(l.summary.aircraft.len(), 2);
    }

    #[test]
    fn a_capture_of_one_channel_and_a_clock_off_by_100_ppm() {
        let sent = [(0.2, 100e3, downlink("G-ABCD", "80", "BA0042", &"POSITION ".repeat(20)))];
        // the transmitter's clock runs 100 ppm slow: the same samples taken as a faster rate
        let iq = synth_capture(&sent, 1.4, 4_560_000.0 * (1.0 - 1e-4), 0.0, 0.1, 9);
        let s = report(&iq, 4_560_000.0, 131.4e6, 100e3).expect("message");
        assert_eq!((s.count, s.messages[0].channel_hz), (1, 131.5e6));
        assert!((s.messages[0].t - 0.253).abs() < 0.02, "{}", s.messages[0].t);
    }

    #[test]
    fn weak_messages_come_through_and_noise_does_not() {
        // 10 dB in 8 kHz of bandwidth: most of them, thanks to the bits turned over
        let (carrier, bandwidth) = (0.2f32 * 0.2, 8e3f32);
        let noise = (carrier / 10.0 * 250e3 / bandwidth).sqrt();
        let sent: Vec<_> = (0..10).map(|k| (0.05 + 0.5 * k as f64, 25e3, downlink("G-ABCD", "80", "BA0042", "3701 POSRPT ALT 360"))).collect();
        let iq = synth_capture(&sent, 5.2, 250e3, 0.0, noise, 5);
        let mut l = Listener::new(250e3, 131.7e6);
        l.push(&iq);
        println!("{} of 10", l.summary.count);
        assert!(l.summary.count >= 7, "{}", l.summary.count);
        assert!(l.summary.messages.iter().all(|m| m.acars.text == "3701 POSRPT ALT 360"));
        let mut quiet = Listener::new(250e3, 131.7e6);
        quiet.push(&synth_capture(&[], 20.0, 250e3, 0.0, 0.1, 6));
        assert_eq!(quiet.summary.count, 0);
    }

    #[test]
    fn a_report_to_air_traffic_control_is_read_from_the_air() {
        let (label, text) = arinc622::demo(0, "G-ABCD", "BA0042", 51.4, -9.2);
        let iq = synth_capture(&[(0.1, 0.0, downlink("G-ABCD", label, "BA0042", &text))], 1.2, 250e3, 300.0, 0.05, 7);
        let mut l = Listener::new(250e3, 131.725e6);
        assert_eq!(l.push(&iq), 1);
        let r = l.summary.messages[0].acars.atc.as_ref().and_then(|a| a.report.as_ref()).unwrap();
        assert!((r.lat - 51.4).abs() < 1e-3 && (r.lon + 9.2).abs() < 1e-3 && r.alt_ft == 36_000, "{r:?}");
    }

    #[test]
    fn a_damaged_message_is_not_passed_on() {
        let mut m = downlink("G-ABCD", "80", "BA0042", "3701 POSRPT ALT 360");
        m[20] ^= 0b0110;
        let iq = synth_capture(&[(0.1, 0.0, m)], 0.8, 250e3, 0.0, 0.05, 7);
        let mut l = Listener::new(250e3, 131.725e6);
        assert_eq!(l.push(&iq), 0);
    }
}
