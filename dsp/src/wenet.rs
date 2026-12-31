//! Wenet, which brings pictures down from radio amateurs' balloons (Project Horus), mostly around 440 MHz: two tones at
//! about 100 kbit/s, 200 kHz wide. Every frame has a preamble, a unique word, 256 bytes and their CRC-16, and 516 parity
//! bits of a repeat-accumulate LDPC code. It comes in two ways, for how a Raspberry Pi feeds the radio: from its serial
//! port, 115.2 kBd, each byte between a start and a stop bit and lowest bit first, or (version 2) from its sound
//! interface, 96 kBd, scrambled and highest bit first.
//!
//! What is in a frame its first byte says: a piece of a picture (`ssdv.rs`), where the balloon is, a text, or something
//! the crew only needs itself.
//!
//! The format is the one of Project Horus' wenet (its wiki, PacketTX.py and WenetPackets.py), and so is the parity check
//! matrix (H2064_516_sparse.h) in `wenet_ldpc.bin`: for each of the twelve columns of a row the 516 rows, two bytes a
//! number, counted from 1. Our own check that it is copied right: each bit of data comes in exactly three rows, and the
//! numbers of a row rise. The code is our own.

use std::sync::LazyLock;

use rustfft::FftPlanner;
use rustfft::num_complex::{Complex32, Complex64};

use crate::dmr::crc_ccitt;
use crate::dvb_fec;
use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::sonde::{Fix, Frame, demo_flight, fm};
use crate::ssdv;

/// How a transmitter is fed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    pub baud: f64,
    /// Each tone from the middle, Hz.
    pub deviation_hz: f64,
    /// Bytes from a serial port: a start bit, eight bits from the lowest, a stop bit. Else scrambled.
    pub serial: bool,
}

pub const WAYS: [Way; 2] = [Way { baud: 115_177.0, deviation_hz: 71_797.0, serial: true }, Way { baud: 96_000.0, deviation_hz: 48_000.0, serial: false }];

/// The least samples a second that hold the signal and its error of frequency.
const RATE: f64 = 400e3;
/// How far off the channel's middle it is looked for, Hz.
const OFF_HZ: f64 = 60e3;
const PREAMBLE: [u8; 16] = [0x55; 16];
const UNIQUE: [u8; 4] = [0xAB, 0xCD, 0xEF, 0x01];
pub const PAYLOAD: usize = 256;
/// The payload with its CRC, and the parity bits behind them, with four zeros at the end.
const DATA: usize = PAYLOAD + 2;
const CHECKS: usize = 516;
const PARITY: usize = CHECKS.div_ceil(8);
const WORD: usize = DATA * 8 + CHECKS;
/// Wrong ones let through among the 64 bits before the data. Of noise, one in some ten millions.
const WRONG: u32 = 12;
/// Places tried in a symbol.
const PHASES: usize = 8;
/// So many samples are taken at a time, s, and the last of them again with the next, so that no frame falls between two.
const BLOCK_S: f64 = 0.12;
const FRAME_S: f64 = 0.031;
const FFT: usize = 256;

const SCRAMBLER: [u8; 125] = [
    0xB9, 0x97, 0x93, 0x13, 0xF7, 0xAB, 0x1E, 0x88, 0x12, 0xC4, 0x28, 0x80, 0x09, 0xF8, 0xB4, 0x92, 0xFC, 0x32, 0xC6, 0xA6, 0xAE, 0xF7, 0x8B, 0x3A, 0xD2,
    0xF1, 0xF1, 0x8A, 0x72, 0xCF, 0x3D, 0xC3, 0x9E, 0x52, 0x6E, 0x7A, 0x7E, 0x37, 0xA2, 0x07, 0x17, 0x71, 0x2D, 0x9D, 0x1C, 0x58, 0xC1, 0xB4, 0x65, 0xE4,
    0xBE, 0x5B, 0xD1, 0x0F, 0xA0, 0x5A, 0x3C, 0x6F, 0xD9, 0x08, 0x9C, 0x6C, 0x5C, 0x6E, 0x85, 0x94, 0xB1, 0x5D, 0xDE, 0xD4, 0xC3, 0x55, 0x20, 0x61, 0xD7,
    0x6A, 0x81, 0x78, 0x52, 0x46, 0x7C, 0x43, 0x40, 0x63, 0xF1, 0x25, 0xCB, 0xF1, 0x8C, 0xA7, 0x83, 0x5C, 0xA3, 0xBA, 0x5C, 0xA3, 0xC5, 0xB6, 0x0F, 0x2A,
    0x64, 0x5F, 0xEC, 0x98, 0xCF, 0xF5, 0xB6, 0x3D, 0x96, 0x42, 0x16, 0x07, 0xEC, 0x20, 0x32, 0x4D, 0xC6, 0x17, 0x92, 0xA6, 0x91, 0xC1, 0x92, 0x43, 0x69,
];

/// The bits of data that each parity bit adds to the one before it.
static ROWS: LazyLock<Vec<[u16; 12]>> = LazyLock::new(|| {
    let at = |i: usize| {
        let b = include_bytes!("wenet_ldpc.bin");
        u16::from_le_bytes([b[2 * i], b[2 * i + 1]]) - 1
    };
    (0..CHECKS).map(|r| std::array::from_fn(|c| at(r + CHECKS * c))).collect()
});

static CODE: LazyLock<dvb_fec::Decoder> = LazyLock::new(|| {
    let parity = |p: usize| (DATA * 8 + p) as u32;
    let check = |(p, row): (usize, &[u16; 12])| {
        let mut c: Vec<u32> = row.iter().map(|&b| b as u32).collect();
        c.extend((p > 0).then(|| parity(p - 1)));
        c.push(parity(p));
        c
    };
    dvb_fec::Decoder::from_checks(WORD, ROWS.iter().enumerate().map(check).collect())
});

impl Way {
    /// Bytes as symbols, 1 the higher tone.
    fn symbols(&self, bytes: &[u8]) -> Vec<u8> {
        let of = |b: &u8| -> Vec<u8> {
            if self.serial {
                std::iter::once(0).chain((0..8).map(|k| b >> k & 1)).chain([1]).collect()
            } else {
                (0..8).rev().map(|k| b >> k & 1).collect()
            }
        };
        bytes.iter().flat_map(of).collect()
    }

    fn per_byte(&self) -> usize {
        if self.serial { 10 } else { 8 }
    }

    /// The last 64 symbols before the data.
    fn lead(&self) -> u64 {
        self.symbols(&[&PREAMBLE[..], &UNIQUE].concat()).iter().fold(0, |a, &b| a << 1 | b as u64)
    }

    /// A payload as symbols on the air.
    fn frame(&self, payload: &[u8; PAYLOAD]) -> Vec<u8> {
        let mut b = payload.to_vec();
        b.extend(crc_ccitt(payload, 0xFFFF).to_le_bytes());
        let mut acc = 0;
        let mut parity = [0u8; PARITY];
        for (p, row) in ROWS.iter().enumerate() {
            acc ^= row.iter().fold(0, |a, &i| a ^ b[i as usize / 8] >> (7 - i % 8) & 1);
            parity[p / 8] |= acc << (7 - p % 8);
        }
        b.extend(parity);
        if !self.serial {
            b.iter_mut().zip(SCRAMBLER.iter().cycle()).for_each(|(b, s)| *b ^= s);
        }
        self.symbols(&[&PREAMBLE[..], &UNIQUE, &b].concat())
    }

    /// The payload from the soft symbols behind the unique word (positive for the higher tone).
    fn payload(&self, soft: &[f32]) -> Option<[u8; PAYLOAD]> {
        let mut llr = Vec::with_capacity(WORD);
        for i in 0..WORD {
            let (byte, bit) = (i / 8, i % 8);
            let at = if self.serial { byte * 10 + 8 - bit } else { i };
            let turned = !self.serial && SCRAMBLER[byte % SCRAMBLER.len()] >> (7 - bit) & 1 == 1;
            // positive for a zero from here on
            llr.push(if turned { soft[at] } else { -soft[at] });
        }
        if !CODE.decode_fast(&mut llr, 30) {
            return None;
        }
        let b: Vec<u8> = llr[..DATA * 8].chunks(8).map(|c| c.iter().fold(0, |a, v| a << 1 | (*v < 0.0) as u8)).collect();
        let payload: [u8; PAYLOAD] = b[..PAYLOAD].try_into().unwrap();
        (crc_ccitt(&payload, 0xFFFF).to_le_bytes() == b[PAYLOAD..]).then_some(payload)
    }
}

// ---------- the radio ----------

/// What a tone adds up to from the first sample to each, so that a symbol's share is a difference.
struct Tone(Vec<Complex64>);

impl Tone {
    fn new(x: &[Complex32], hz: f64, rate: f64) -> Self {
        let turn = Complex64::from_polar(1.0, -2.0 * std::f64::consts::PI * hz / rate);
        let (mut w, mut sum) = (Complex64::new(1.0, 0.0), Complex64::default());
        let mut out = Vec::with_capacity(x.len() + 1);
        out.push(sum);
        for v in x {
            sum += Complex64::new(v.re as f64, v.im as f64) * w;
            w *= turn;
            out.push(sum);
        }
        Self(out)
    }

    fn at(&self, t: f64) -> Complex64 {
        let i = t as usize;
        self.0[i] + (self.0[i + 1] - self.0[i]) * (t - i as f64)
    }

    /// The power from `t` on for `n` samples.
    fn power(&self, t: f64, n: f64) -> f32 {
        ((self.at(t + n) - self.at(t)).norm_sqr() / n) as f32
    }
}

pub struct Demodulator {
    rate: f64,
    mixer: Mixer,
    narrow: ComplexDecimator,
    x: Vec<Complex32>,
    /// Samples dropped from the front.
    gone: u64,
    /// Where the next frame may begin, in samples of the stream.
    from: f64,
    spectrum: Vec<f32>,
    /// The way frames came last, which is tried first.
    way: usize,
}

impl Demodulator {
    /// None for a stream too narrow for the signal, or with it at its edge.
    pub fn new(fs: f64, offset_hz: f64) -> Option<Self> {
        let factor = (fs / RATE) as usize;
        let rate = fs / factor as f64;
        (factor > 0 && offset_hz.abs() + 100e3 < fs / 2.0).then(|| Self {
            rate,
            mixer: Mixer::new(offset_hz, fs),
            narrow: ComplexDecimator::new(lowpass((12 * factor) | 1, 0.4 * rate, fs), factor),
            x: Vec::new(),
            gone: 0,
            from: 0.0,
            spectrum: vec![0.0; FFT],
            way: 0,
        })
    }

    /// Samples in, payloads whose CRC held out, each with its time, s.
    pub fn push(&mut self, iq: &[Complex32]) -> Vec<(f64, [u8; PAYLOAD])> {
        let mut iq = iq.to_vec();
        self.mixer.process(&mut iq);
        self.narrow.process(&iq, &mut self.x);
        let mut out = Vec::new();
        let block = ((BLOCK_S + FRAME_S) * self.rate) as usize;
        while self.x.len() >= block {
            let x: Vec<Complex32> = self.x[..block].to_vec();
            self.weigh(&x);
            for k in 0..WAYS.len() {
                let way = (self.way + k) % WAYS.len();
                let got = self.read(&WAYS[way], &x);
                if !got.is_empty() {
                    self.way = way;
                    out.extend(got);
                    break;
                }
            }
            let n = (BLOCK_S * self.rate) as usize;
            self.x.drain(..n);
            self.gone += n as u64;
        }
        out
    }

    /// Adds samples to the spectrum of the last half a second or so.
    fn weigh(&mut self, x: &[Complex32]) {
        let fft = FftPlanner::new().plan_fft_forward(FFT);
        self.spectrum.iter_mut().for_each(|v| *v *= 0.7);
        for piece in x.chunks_exact(FFT) {
            let mut p = piece.to_vec();
            fft.process(&mut p);
            self.spectrum.iter_mut().zip(&p).for_each(|(s, v)| *s += v.norm_sqr());
        }
    }

    /// The middle of the two tones: where the spectrum has the most around both.
    fn middle(&self, way: &Way) -> f64 {
        let bin = self.rate / FFT as f64;
        let half = (way.baud / 5.0 / bin).round() as i64;
        let around = |hz: f64| -> f32 {
            let c = (hz / bin).round() as i64;
            (c - half..=c + half).map(|k| self.spectrum[k.rem_euclid(FFT as i64) as usize]).sum()
        };
        let steps = (OFF_HZ / bin) as i64;
        // the lower of the two counts more: another signal beside this one has no second tone
        let fit = |k: &i64| {
            let (a, b) = (around(*k as f64 * bin - way.deviation_hz), around(*k as f64 * bin + way.deviation_hz));
            a.min(b) + 0.1 * a.max(b)
        };
        let best = (-steps..=steps).max_by(|a, b| fit(a).total_cmp(&fit(b))).unwrap();
        // where the fit is as good to both sides
        let near: Vec<i64> = (best - 2..=best + 2).collect();
        let floor = near.iter().map(&fit).fold(f32::MAX, f32::min);
        let weight: Vec<f32> = near.iter().map(|k| fit(k) - floor).collect();
        let sum: f32 = weight.iter().sum();
        if sum <= 0.0 { best as f64 * bin } else { near.iter().zip(&weight).map(|(k, w)| *k as f64 * *w as f64).sum::<f64>() / sum as f64 * bin }
    }

    /// All the frames of one way in a block.
    fn read(&mut self, way: &Way, x: &[Complex32]) -> Vec<(f64, [u8; PAYLOAD])> {
        let middle = self.middle(way);
        let (low, high) = (Tone::new(x, middle - way.deviation_hz, self.rate), Tone::new(x, middle + way.deviation_hz, self.rate));
        let sym = self.rate / way.baud;
        let lead = way.lead();
        let body = (DATA + PARITY) * way.per_byte();
        let last = x.len() as f64 - 3.0;
        let mut found: Vec<(f64, u32, f32, bool)> = Vec::new();
        for phase in 0..PHASES {
            let (mut bits, mut n) = (0u64, 0);
            let mut t = phase as f64 * sym / PHASES as f64;
            // how clearly the last bits were told apart, to choose among neighbours
            let mut clear = 0f32;
            while t + sym < last {
                let (a, b) = (low.power(t, sym), high.power(t, sym));
                bits = bits << 1 | (b > a) as u64;
                clear = clear * 0.97 + (b - a).abs() / (a + b + 1e-20);
                n += 1;
                t += sym;
                let wrong = (bits ^ lead).count_ones();
                if n >= 64 && !(WRONG + 1..64 - WRONG).contains(&wrong) {
                    let turned = wrong > 32;
                    found.push((t, if turned { 64 - wrong } else { wrong }, clear, turned));
                }
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out = Vec::new();
        let mut rest = &found[..];
        while let Some(first) = rest.first() {
            let n = rest.iter().take_while(|f| f.0 < first.0 + 2.0 * sym).count();
            let best = rest[..n].iter().min_by(|a, b| (a.1 as f32 - 0.2 * a.2).total_cmp(&(b.1 as f32 - 0.2 * b.2))).unwrap();
            rest = &rest[n..];
            let at = self.gone as f64 + best.0;
            if at < self.from || best.0 + (body as f64 + 2.0) * sym > last {
                continue;
            }
            let soft = follow(&low, &high, best.0, sym, body, lead, best.3);
            if let Some(p) = way.payload(&soft) {
                self.from = at + (body - 64) as f64 * sym;
                out.push(((at - 64.0 * sym) / self.rate, p));
            }
        }
        out
    }
}

/// `n` soft symbols from `t` on, with the clock followed: every 64 symbols the sixteenth of a symbol to either side is
/// taken if the tones stand further apart there.
fn follow(low: &Tone, high: &Tone, mut t: f64, sym: f64, n: usize, lead: u64, turned: bool) -> Vec<f32> {
    // the level of a tone and of the noise, from the 64 symbols that are known
    let (mut right, mut wrong) = (0f32, 0f32);
    for k in 0..64 {
        let at = t - (64 - k) as f64 * sym;
        let (a, b) = (low.power(at.max(0.0), sym), high.power(at.max(0.0), sym));
        let up = (lead >> (63 - k) & 1 == 1) != turned;
        right += if up { b } else { a };
        wrong += if up { a } else { b };
    }
    let noise = (wrong / 64.0).max(right / 64.0 * 1e-3);
    let level = (right / 64.0 - noise).max(noise * 0.1).sqrt();
    let likely = |e: f32| {
        let x = 2.0 * level * e.sqrt() / noise;
        if x < 3.0 { (1.0 + x * x / 4.0 + x.powi(4) / 64.0 + x.powi(6) / 2304.0).ln() } else { x - 0.5 * (std::f32::consts::TAU * x).ln() }
    };
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let m = 64.min(n - out.len());
        let read = |dt: f64| -> Vec<(f32, f32)> { (0..m).map(|k| t + dt + k as f64 * sym).map(|t| (low.power(t, sym), high.power(t, sym))).collect() };
        let apart = |x: &[(f32, f32)]| x.iter().map(|(a, b)| (a - b).abs()).sum::<f32>();
        let mut best = (0.0, read(0.0));
        let mut top = apart(&best.1) * 1.01;
        for dt in [-sym / 16.0, sym / 16.0] {
            let x = read(dt);
            if apart(&x) > top {
                top = apart(&x);
                best = (dt, x);
            }
        }
        out.extend(best.1.iter().map(|&(a, b)| (likely(b) - likely(a)) * if turned { -1.0 } else { 1.0 }));
        t += best.0 + m as f64 * sym;
    }
    out
}

// ---------- what the frames say ----------

/// Keeps this many texts, the newest last.
const TEXTS: usize = 20;
/// A balloon says who it is in its pictures only. One that sends none goes without a name after this long, s.
const NAMELESS_S: f64 = 10.0;
/// And one that sends pictures but no place is said to be there this often, s.
const PLACELESS_S: f64 = 5.0;

pub struct Decoder {
    demodulator: Option<Demodulator>,
    pub packets: u32,
    /// Each once, the one that came last at the end.
    pub texts: Vec<String>,
    pub album: ssdv::Album,
    callsign: Option<String>,
    first_s: Option<f64>,
    /// When it last said where it is, or was said to be there without.
    told_s: f64,
}

impl Decoder {
    /// From complex samples at `fs`, with the channel `offset_hz` from the middle.
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { demodulator: Demodulator::new(fs, offset_hz), packets: 0, texts: Vec::new(), album: ssdv::Album::default(), callsign: None, first_s: None, told_s: f64::NEG_INFINITY }
    }

    /// Whether a balloon is heard that has not said its callsign yet.
    pub fn unnamed(&self) -> bool {
        self.packets > 0 && self.callsign.is_none()
    }

    pub fn push(&mut self, iq: &[Complex32]) -> Vec<(f64, Frame)> {
        let Some(d) = &mut self.demodulator else { return Vec::new() };
        let got = d.push(iq);
        got.iter().filter_map(|(t, p)| self.packet(*t, p).map(|f| (*t, f))).collect()
    }

    /// Takes in one payload, and gives where the balloon is if it says so.
    pub fn packet(&mut self, t: f64, p: &[u8; PAYLOAD]) -> Option<Frame> {
        self.packets += 1;
        let first = *self.first_s.get_or_insert(t);
        let mut frame = match p[0] {
            0x00 => {
                self.text(&p[1..]);
                None
            }
            // a payload beside the main one: its number, and a packet of the same kinds
            0x03 if p[2] == 0x00 => {
                self.text(&p[3..]);
                None
            }
            0x01 => position(p, 1),
            0x54 => {
                let n = p[3].min(6) as usize;
                self.named(&String::from_utf8_lossy(&p[4..4 + n]));
                position(p, 11)
            }
            0x55 => {
                if let Some(callsign) = self.album.add(t, p) {
                    self.named(&callsign);
                }
                (t - first.max(self.told_s) > PLACELESS_S).then(|| Frame { kind: "Wenet", blocks_ok: 1, blocks: 1, ..Default::default() })
            }
            _ => None,
        }?;
        // nobody else can be told from it, so it goes by what it sends
        let nameless = (t - first > NAMELESS_S).then_some("?");
        frame.serial = self.callsign.as_deref().or(nameless)?.to_string();
        self.told_s = t;
        Some(frame)
    }

    fn named(&mut self, callsign: &str) {
        let c: String = callsign.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '/').collect();
        if !c.is_empty() {
            self.callsign = Some(c);
        }
    }

    /// The length of a text, its number and the text.
    fn text(&mut self, p: &[u8]) {
        let n = p[0] as usize;
        let bytes = &p[3..p.len().min(3 + n)];
        let text: String = bytes.iter().filter(|b| (0x20..0x7F).contains(*b)).map(|&b| b as char).collect();
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.texts.retain(|x| *x != text);
        self.texts.push(text);
        let over = self.texts.len().saturating_sub(TEXTS);
        self.texts.drain(..over);
    }
}

/// Whether a balloon sends `offset_hz` from the centre of a capture: a few frames are enough to tell.
pub fn there(iq: &[Complex32], fs: f64, offset_hz: f64) -> bool {
    let mut d = Decoder::new(fs, offset_hz);
    d.push(&iq[..iq.len().min((0.35 * fs) as usize)]);
    d.packets > 0
}

/// Where the balloon is, from the fields that begin at `at`: GPS week and time, then position and speed. They are the same
/// in the packets of the receiver and in those sent with every picture.
fn position(p: &[u8], at: usize) -> Option<Frame> {
    let float = |i: usize| f32::from_be_bytes([p[at + i], p[at + i + 1], p[at + i + 2], p[at + i + 3]]) as f64;
    let week = u16::from_be_bytes([p[at], p[at + 1]]) as f64;
    let ms = u32::from_be_bytes([p[at + 2], p[at + 3], p[at + 4], p[at + 5]]) as f64;
    let mut f = Frame { kind: "Wenet", frame: (ms / 1000.0) as u32 as u16, blocks_ok: 1, blocks: 1, ..Default::default() };
    f.satellites = Some(p[at + 31]);
    // no fix, no place
    if p[at + 32] < 2 {
        return Some(f);
    }
    f.set_position(float(7), float(11), float(15));
    f.speed_kmh = Some(float(19)).filter(|v| (0.0..2_000.0).contains(v));
    f.heading = Some(float(23)).filter(|v| (0.0..=360.0).contains(v));
    f.climb_ms = Some(float(27)).filter(|v| v.abs() < 300.0);
    f.gps_time_ms = (week > 1_600.0 && ms < 604_800e3).then(|| 315_964_800e3 + week * 604_800e3 + ms - p[at + 6] as f64 * 1e3);
    if at == 1 {
        let mv = u16::from_be_bytes([p[73], p[74]]);
        // what isn't measured is left at the filling
        f.battery_v = (mv != 0x5555 && mv > 0).then_some(mv as f64 / 1000.0);
    }
    Some(f)
}

// ---------- synthesis (tests and the demo) ----------

/// The packet of the balloon's receiver.
fn gps(at: &Fix) -> [u8; PAYLOAD] {
    let mut p = [0x55; PAYLOAD];
    p[0] = 0x01;
    let since = at.unix_ms / 1e3 - 315_964_800.0 + 18.0;
    let (east, north, up) = at.v_enu;
    let mut put = |i: usize, b: &[u8]| p[i..i + b.len()].copy_from_slice(b);
    put(1, &((since / 604_800.0) as u16).to_be_bytes());
    put(3, &((since % 604_800.0 * 1e3).round() as u32).to_be_bytes());
    put(7, &[18]);
    let heading = east.atan2(north).to_degrees().rem_euclid(360.0);
    for (i, v) in [at.lat, at.lon, at.alt, east.hypot(north) * 3.6, heading, up].iter().enumerate() {
        put(8 + 4 * i, &(*v as f32).to_be_bytes());
    }
    put(32, &[11, 3, 6]);
    put(73, &3710u16.to_be_bytes());
    p
}

fn text(id: u16, words: &str) -> [u8; PAYLOAD] {
    let mut p = [0x55; PAYLOAD];
    p[0] = 0x00;
    p[1] = words.len() as u8;
    p[2..4].copy_from_slice(&id.to_be_bytes());
    p[4..4 + words.len()].copy_from_slice(words.as_bytes());
    p
}

/// Payloads on the air one after another from the first sample on, `gap_s` between them, for `secs`.
#[allow(clippy::too_many_arguments)]
pub fn transmit(way: &Way, payloads: &[[u8; PAYLOAD]], gap_s: f64, secs: f64, fs: f64, offset_hz: f64, ppm: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let baud = way.baud * (1.0 + ppm * 1e-6);
    let mut tones = Vec::new();
    for p in payloads {
        tones.extend(way.frame(p).iter().map(|&b| 2.0 * b as f32 - 1.0));
        // reversals, as an idle transmitter's
        tones.extend((0..(gap_s * way.baud) as usize).map(|i| (i % 2) as f32 * 2.0 - 1.0));
    }
    let freq: Vec<f32> = (0..(secs * fs) as usize).map(|i| tones[(i as f64 / fs * baud) as usize % tones.len()]).collect();
    fm(&freq, way.deviation_hz, fs, offset_hz, noise, seed)
}

/// The demo's balloon, `t0` s after its launch near (lat, lon): a picture, over and over, with where it is and a text in
/// between. The picture has a number of its own each time round.
pub fn synth_capture(lat: f64, lon: f64, t0: f64, secs: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    static PICTURE: LazyLock<Vec<[u8; PAYLOAD]>> = LazyLock::new(|| ssdv::encode("DEMO-2", 0, 640, &ssdv::demo_picture(640, 480), 4, false));
    const GAP_S: f64 = 0.004;
    let way = &WAYS[1];
    let every = (PREAMBLE.len() + UNIQUE.len() + DATA + PARITY) as f64 * 8.0 / way.baud + (GAP_S * way.baud).floor() / way.baud;
    let first = (t0 / every).floor() as usize;
    let n = (secs / every) as usize + 2;
    let round = PICTURE.len() + PICTURE.len() / 15 + 2;
    let payloads: Vec<[u8; PAYLOAD]> = (first..first + n)
        .map(|k| {
            let (turn, i) = (k / round, k % round);
            match i % 16 {
                0 => gps(&demo_flight(lat, lon, k as f64 * every)),
                8 if i < 16 => text(turn as u16, "Demo flight. Photo every minute"),
                // the places and the text before it are not packets of the picture
                _ => ssdv::renumbered(&PICTURE[(i - i / 16 - 1 - (i > 8) as usize).min(PICTURE.len() - 1)], turn as u8),
            }
        })
        .collect();
    let late = t0 - first as f64 * every;
    let skip = (late * fs) as usize;
    transmit(way, &payloads, GAP_S, late + secs, fs, offset_hz, 0.0, noise, seed).split_off(skip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Lcg;

    fn listen(x: &[Complex32], fs: f64) -> Decoder {
        let mut d = Decoder::new(fs, 0.0);
        x.chunks(1 << 15).for_each(|c| {
            d.push(c);
        });
        d
    }

    fn some(n: usize) -> Vec<[u8; PAYLOAD]> {
        (0..n).map(|k| std::array::from_fn(|i| if i == 0 { 0x56 } else { ((i * 31 + k * 7) ^ i >> 3) as u8 })).collect()
    }

    #[test]
    fn the_matrix_is_whole() {
        let mut times = [0; DATA * 8];
        for row in ROWS.iter() {
            assert!(row.windows(2).all(|w| w[0] < w[1]));
            row.iter().for_each(|&i| times[i as usize] += 1);
        }
        assert!(times.iter().all(|&n| n == 3));
        // what the encoder makes is a word of the code, in both ways, and a CRC alone is not enough
        for way in &WAYS {
            let p = some(1)[0];
            let symbols = way.frame(&p);
            let at = (PREAMBLE.len() + UNIQUE.len()) * way.per_byte();
            let mut soft: Vec<f32> = symbols[at..].iter().map(|&b| if b == 1 { 4.0 } else { -4.0 }).collect();
            assert_eq!(way.payload(&soft), Some(p));
            // 25 wrong symbols anywhere, as sure of themselves as the right ones: about 40 are too many
            let mut g = Lcg(5);
            for _ in 0..25 {
                let i = ((g.next() + 0.5) * soft.len() as f32) as usize % soft.len();
                soft[i] = -soft[i];
            }
            assert_eq!(way.payload(&soft), Some(p));
        }
    }

    #[test]
    fn both_ways_off_their_frequency_and_with_a_bad_clock() {
        for (way, fs) in [(&WAYS[0], 1.2e6), (&WAYS[1], 1.2e6), (&WAYS[0], 480e3), (&WAYS[1], 480e3)] {
            for (off, ppm) in [(-25e3, 60.0), (17e3, -60.0)] {
                let x = transmit(way, &some(30), 0.0, 1.0, fs, off, ppm, 0.3, 3);
                let d = listen(&x, fs);
                assert!(d.packets >= 28, "{} baud at {fs}, {off} Hz off: {}", way.baud, d.packets);
            }
        }
    }

    #[test]
    fn a_receiver_that_turns_the_spectrum_over_reads_it_too() {
        let x: Vec<Complex32> = transmit(&WAYS[1], &some(10), 0.01, 0.5, 600e3, 9e3, 0.0, 0.1, 3).iter().map(|v| v.conj()).collect();
        assert!(listen(&x, 600e3).packets >= 10);
    }

    #[test]
    fn weak_ones() {
        let fs = 600e3;
        for way in &WAYS {
            for (db, least) in [(7.0, 30), (8.0, 32)] {
                let noise = (0.09 * 6.0 * fs / way.baud / 10f64.powf(db / 10.0)).sqrt() as f32;
                let d = listen(&transmit(way, &some(30), 0.0, 1.0, fs, 11e3, 20.0, noise, 5), fs);
                assert!(d.packets >= least, "{} baud, {db} dB: {}", way.baud, d.packets);
            }
        }
    }

    #[test]
    fn a_balloon_says_who_and_where_it_is_and_shows_a_picture() {
        let fs = 600e3;
        let x = synth_capture(50.1, 18.5, 601.0, 4.0, fs, 5e3, 0.1, 7);
        let mut d = Decoder::new(fs, 0.0);
        let frames: Vec<(f64, Frame)> = x.chunks(1 << 15).flat_map(|c| d.push(c)).collect();
        assert!(d.packets > 120 && frames.len() >= 6, "{} packets, {} of the place", d.packets, frames.len());
        let f = &frames.last().unwrap().1;
        assert_eq!((f.kind, f.serial.as_str(), f.satellites, f.battery_v), ("Wenet", "DEMO-2", Some(11), Some(3.71)));
        let at = demo_flight(50.1, 18.5, 601.0 + frames.last().unwrap().0);
        assert!((f.lat.unwrap() - at.lat).abs() < 1e-4 && (f.lon.unwrap() - at.lon).abs() < 1e-4 && (f.alt_m.unwrap() - at.alt).abs() < 2.0, "{f:?}");
        assert!((f.speed_kmh.unwrap() - 40.0).abs() < 0.2 && (f.heading.unwrap() - 68.3).abs() < 0.1 && (f.climb_ms.unwrap() - 5.0).abs() < 0.01);
        assert!((f.gps_time_ms.unwrap() - at.unix_ms).abs() < 100.0, "{f:?}");
        let about = d.album.about().pop().unwrap();
        assert_eq!((about.callsign.as_str(), about.width, about.height), ("DEMO-2", 640, 480));
        assert!(!d.unnamed());
    }

    #[test]
    fn the_demo_sends_whole_pictures() {
        let fs = 600e3;
        let x = synth_capture(50.1, 18.5, 601.0, 7.0, fs, 5e3, 0.03, 7);
        let about = listen(&x, fs).album.about();
        // the first one was under way, the last one is still coming
        assert!(about.len() >= 3 && about[1..about.len() - 1].iter().all(|p| p.whole), "{about:?}");
    }

    #[test]
    fn texts_are_kept_once_each() {
        let mut d = Decoder::new(600e3, 0.0);
        for (t, words) in [(0.0, "Hello"), (1.0, "World"), (2.0, "Hello")] {
            assert!(d.packet(t, &text(1, words)).is_none());
        }
        // through another payload
        let mut p = [0x55; PAYLOAD];
        p[..2].copy_from_slice(&[0x03, 7]);
        p[2..].copy_from_slice(&text(1, "From beside")[..PAYLOAD - 2]);
        d.packet(3.0, &p);
        assert_eq!(d.texts, ["World", "Hello", "From beside"]);
        assert!(d.unnamed());
    }

    #[test]
    fn nothing_in_noise_or_in_other_data() {
        let fs = 600e3;
        let mut g = Lcg(9);
        let noise: Vec<Complex32> = (0..(4.0 * fs) as usize).map(|_| Complex32::new(g.next(), g.next())).collect();
        assert_eq!(listen(&noise, fs).packets, 0);
        // two tones at the same rate that say nothing
        let bits: Vec<f32> = (0..(2.0 * fs) as usize).scan((0, 1.0), |s, i| {
            let k = (i as f64 / fs * 96_000.0) as usize;
            if k != s.0 {
                *s = (k, if g.next() > 0.0 { 1.0 } else { -1.0 });
            }
            Some(s.1)
        }).collect();
        assert_eq!(listen(&fm(&bits, 48e3, fs, 0.0, 0.05, 3), fs).packets, 0);
    }
}
