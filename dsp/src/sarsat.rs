//! Distress beacons on 406.0–406.1 MHz, which the satellites of COSPAS-SARSAT listen for all over the world: EPIRBs of
//! ships, ELTs of aircraft and PLBs that people carry. A burst of half a second about every 50 s: 160 ms of bare
//! carrier, then 112 or 144 bits at 400 bit/s, biphase-L, as ±1.1 rad of phase. First-generation beacons, after
//! C/S T.001 (Issue 4, Revision 7); the second generation's spread spectrum (C/S T.018) is not read.
//!
//! A ship or an aircraft is named the way it is in AIS and ADS-B, by what the beacon sends itself. A personal beacon is
//! somebody in distress, so it gives its country and whether it sends a position, never the position or its number.
//!
//! The way in: a line that stands for longer than noise does, its frequency from the bare carrier, the phase followed on
//! what the modulation leaves of it, the 24 bits of synchronisation, the bit rate that opens the eye most, and two BCH
//! codes. Checked on the specification's own examples and on synthetic bursts only.

use rustfft::{FftPlanner, num_complex::Complex32};
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass, taps_for};
use crate::fm::Mixer;

/// The band, the same everywhere, and nothing else in it.
pub const BAND_HZ: (f64, f64) = (406.0e6, 406.1e6);
const MIDDLE_HZ: f64 = 406.05e6;
/// Half the band, and a crystal's error.
const HALF_HZ: f64 = 60e3;
const BAUD: f64 = 400.0;
const CARRIER_S: f64 = 0.16;
const LONGEST_S: f64 = 0.53;
/// Fifteen ones, then the frame's pattern; in a self-test its last eight bits are the other way round.
const SYNC: u32 = 0b111111111111111_000101111;
const SELF_TEST: u32 = 0b111111111111111_011010000;
/// x²¹+x¹⁸+x¹⁷+x¹⁵+x¹⁴+x¹²+x¹¹+x⁸+x⁷+x⁶+x⁵+x+1
const BCH1: u32 = 0b1001101101100111100011;
/// x¹²+x¹⁰+x⁸+x⁵+x⁴+x³+1
const BCH2: u32 = 0b1010100111001;

/// Whom the beacon belongs to, where the message says it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Owner {
    Mmsi(String),
    CallSign(String),
    Registration(String),
    /// The aircraft's 24-bit address, as in ADS-B.
    Icao(String),
    /// The three letters of an airline.
    Operator(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Message {
    /// "distress", "self_test", "test" (a test's own protocol), "calibration" (the system's own beacons), "security" (a
    /// ship under attack) or "cancelled".
    pub alert: &'static str,
    /// "epirb" of a ship, "elt" of an aircraft, "plb" of a person; none in tests and national formats.
    pub beacon: Option<&'static str>,
    /// ITU's number of the country where it is registered, as in an MMSI.
    pub country: u16,
    pub owner: Option<Owner>,
    /// The message has a position; what it is only for ships and aircraft.
    pub placed: bool,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// How far off the position may be for its rounding alone.
    pub within_m: Option<u32>,
    /// What happened, if somebody set it: "fire", "flooding", "collision", "grounding", "listing", "sinking", "adrift",
    /// "abandoning", "medical", "disabled".
    pub emergency: Vec<&'static str>,
    /// Switched on by itself (true) or by hand, where the message tells.
    pub automatic: Option<bool>,
    /// It also sends on 121.5 MHz, for rescuers to home in on.
    pub homing: Option<bool>,
    /// The lower and the upper edge of an aircraft's altitude, m.
    pub altitude_m: Option<(u16, Option<u16>)>,
    /// The satellites have told the beacon that its alert got through.
    pub acknowledged: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Beacon {
    /// The start of the bits, s from the start of the capture.
    pub at_s: f64,
    pub freq_hz: f64,
    #[serde(flatten)]
    pub message: Message,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Each beacon once, its last message.
    pub beacons: Vec<Beacon>,
    pub bursts: u32,
    pub seconds: f64,
}

// ---------- the codes ----------

/// What is left of `bits` (the first one highest) divided by the generator of degree `n`.
fn remainder(bits: &[u8], generator: u32, n: usize) -> u32 {
    bits.iter().fold(0u32, |r, &b| {
        let r = r << 1 | b as u32;
        if r >> n & 1 == 1 { r ^ generator } else { r }
    })
}

/// Puts right up to `most` wrong bits of a codeword; false when there are more.
fn correct(word: &mut [u8], generator: u32, n: usize, most: usize) -> bool {
    let s = remainder(word, generator, n);
    if s == 0 {
        return true;
    }
    let one: Vec<u32> = (0..word.len())
        .map(|i| {
            let mut e = vec![0u8; word.len()];
            e[i] = 1;
            remainder(&e, generator, n)
        })
        .collect();
    fn search(s: u32, one: &[u32], from: usize, left: usize, out: &mut Vec<usize>) -> bool {
        for i in from..one.len() {
            let rest = s ^ one[i];
            if rest == 0 || left > 1 && search(rest, one, i + 1, left - 1, out) {
                out.push(i);
                return true;
            }
        }
        false
    }
    let wrong = (1..=most).find_map(|k| {
        let mut out = Vec::new();
        search(s, &one, 0, k, &mut out).then_some(out)
    });
    for &i in wrong.iter().flatten() {
        word[i] ^= 1;
    }
    wrong.is_some()
}

// ---------- the message ----------

/// The bits of a message by the numbers the specification gives them, from 25 on.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn bit(&self, n: usize) -> bool {
        self.0[n - 25] == 1
    }

    fn value(&self, from: usize, to: usize) -> u32 {
        (from..=to).fold(0, |v, n| v << 1 | self.bit(n) as u32)
    }

    /// Letters and digits in the modified Baudot code, six bits each.
    fn baudot(&self, from: usize, letters: usize) -> Option<String> {
        (0..letters).map(|k| baudot(self.value(from + 6 * k, from + 6 * k + 5))).collect()
    }

    /// Three letters in five bits each: their first bit is always a one.
    fn operator(&self, from: usize) -> Option<Owner> {
        let s: Option<String> = (0..3).map(|k| baudot(0b100000 | self.value(from + 5 * k, from + 5 * k + 4))).collect();
        s.filter(|s| s.chars().all(|c| c.is_ascii_uppercase())).map(Owner::Operator)
    }

    /// The last six digits of an MMSI, whose first three are the country.
    fn mmsi(&self, from: usize) -> Option<Owner> {
        let n = self.value(from, from + 19);
        (n <= 999_999).then(|| Owner::Mmsi(format!("{:03}{n:06}", self.value(27, 36))))
    }

    fn icao(&self, from: usize) -> Option<Owner> {
        Some(Owner::Icao(format!("{:06X}", self.value(from, from + 23))))
    }

    /// Minutes in four or five bits and steps of four seconds, with a sign, in degrees; none for the default.
    fn offset(&self, from: usize, minutes: usize) -> Option<f64> {
        let (m, s) = (self.value(from + 1, from + minutes), self.value(from + minutes + 1, from + minutes + 4));
        (s < 15).then(|| (m as f64 / 60.0 + s as f64 * 4.0 / 3600.0) * if self.bit(from) { 1.0 } else { -1.0 })
    }
}

/// Table A3. Letters begin with a one.
fn baudot(v: u32) -> Option<char> {
    Some(match v {
        0b111000 => 'A',
        0b110011 => 'B',
        0b101110 => 'C',
        0b110010 => 'D',
        0b110000 => 'E',
        0b110110 => 'F',
        0b101011 => 'G',
        0b100101 => 'H',
        0b101100 => 'I',
        0b111010 => 'J',
        0b111110 => 'K',
        0b101001 => 'L',
        0b100111 => 'M',
        0b100110 => 'N',
        0b100011 => 'O',
        0b101101 => 'P',
        0b111101 => 'Q',
        0b101010 => 'R',
        0b110100 => 'S',
        0b100001 => 'T',
        0b111100 => 'U',
        0b101111 => 'V',
        0b111001 => 'W',
        0b110111 => 'X',
        0b110101 => 'Y',
        0b110001 => 'Z',
        0b100100 => ' ',
        0b011000 => '-',
        0b010111 => '/',
        0b001101 => '0',
        0b011101 => '1',
        0b011001 => '2',
        0b010000 => '3',
        0b001010 => '4',
        0b000001 => '5',
        0b010101 => '6',
        0b011100 => '7',
        0b001100 => '8',
        0b000011 => '9',
        _ => return None,
    })
}

const MARITIME: [&[&str]; 9] = [&[], &["fire"], &["flooding"], &["collision"], &["grounding"], &["listing"], &["sinking"], &["adrift"], &["abandoning"]];

/// The upper edges of an ELT(DT)'s steps of altitude, m.
const STEPS_M: [u16; 14] = [400, 800, 1200, 1600, 2200, 2800, 3400, 4000, 4800, 5600, 6600, 7600, 8800, 10000];

/// A place in degrees without its sign, first as coarse as the first field has it, then with the second one's offset.
struct Place {
    south: bool,
    west: bool,
    lat: f64,
    lon: f64,
    within_m: u32,
}

/// Coarse fields: where each half begins (its sign first), how many bits it has and how many of its steps a degree has.
fn coarse(f: &Fields, at: (usize, usize), bits: (usize, usize), steps: f64) -> Option<Place> {
    let (lat, lon) = (f.value(at.0 + 1, at.0 + bits.0), f.value(at.1 + 1, at.1 + bits.1));
    let (lat, lon) = (lat as f64 / steps, lon as f64 / steps);
    let within_m = (60.0 / steps / 2.0 * 1852.0) as u32;
    (lat <= 90.0 && lon <= 180.0).then(|| Place { south: f.bit(at.0), west: f.bit(at.1), lat, lon, within_m })
}

/// Degrees, then minutes in steps of `step`.
fn by_minutes(f: &Fields, at: (usize, usize), bits: usize, step: u32) -> Option<Place> {
    let of = |from: usize, degrees: usize| {
        let (d, m) = (f.value(from + 1, from + degrees), f.value(from + degrees + 1, from + degrees + bits) * step);
        (m < 60).then(|| d as f64 + m as f64 / 60.0)
    };
    let (lat, lon) = (of(at.0, 7)?, of(at.1, 8)?);
    (lat <= 90.0 && lon <= 180.0).then(|| Place { south: f.bit(at.0), west: f.bit(at.1), lat, lon, within_m: step * 926 })
}

impl Place {
    fn moved(mut self, by: Option<(f64, f64)>) -> Self {
        if let Some((lat, lon)) = by {
            self.lat = (self.lat + lat).clamp(0.0, 90.0);
            self.lon = (self.lon + lon).clamp(0.0, 180.0);
            self.within_m = 62;
        }
        self
    }
}

/// The message in the bits from 25 on: 61 whose code held, and the second field's 26 (or the short message's last six) if
/// there are any. `None` for a combination that no beacon sends.
fn parse(first: &[u8], second: Option<&[u8]>, self_test: bool) -> Option<Message> {
    let mut all = first[..61].to_vec();
    all.resize(82, 0);
    all.extend(second.unwrap_or(&[]));
    all.resize(108, 0);
    let long = first[0] == 1;
    let second = second.is_some();
    let f = Fields(&all);
    let mut m = Message { alert: "distress", country: f.value(27, 36) as u16, ..Default::default() };
    let mut place = None;
    if f.bit(26) {
        let serial = f.value(40, 42);
        match f.value(37, 39) {
            0b010 => {
                m.beacon = Some("epirb");
                let s = f.baudot(40, 6)?.trim().to_string();
                m.owner = Some(if s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()) { Owner::Mmsi(format!("{:03}{s}", m.country)) } else { Owner::CallSign(s) });
            }
            0b110 => {
                m.beacon = Some("epirb");
                let digits: String = (0..3).filter_map(|k| char::from_digit(f.value(64 + 4 * k, 67 + 4 * k), 10)).collect();
                m.owner = Some(Owner::CallSign(format!("{}{digits}", f.baudot(40, 4)?).trim().to_string()));
            }
            0b001 => {
                m.beacon = Some("elt");
                m.owner = Some(Owner::Registration(f.baudot(40, 7)?.trim().to_string()));
            }
            0b011 => {
                m.beacon = Some(match serial {
                    0b000 | 0b001 | 0b011 => "elt",
                    0b010 | 0b100 => "epirb",
                    0b110 => "plb",
                    _ => return None,
                });
                m.owner = match serial {
                    0b001 => f.baudot(44, 3).filter(|s| s.chars().all(|c| c.is_ascii_uppercase())).map(Owner::Operator),
                    0b011 => f.icao(44),
                    _ => None,
                };
            }
            0b111 => m.alert = "test",
            0b000 => m.alert = "calibration",
            0b100 => {}
            _ => return None,
        }
        if m.beacon.is_some() {
            m.homing = Some(f.value(84, 85) == 0b01);
            if long && second {
                place = by_minutes(&f, (108, 120), 4, 4);
            } else if !long && second {
                m.automatic = Some(f.bit(108));
                if f.bit(107) {
                    let code = f.value(109, 112) as usize;
                    m.emergency = if m.beacon == Some("epirb") {
                        MARITIME.get(code).copied().unwrap_or(&[]).to_vec()
                    } else {
                        ["fire", "medical", "disabled"].into_iter().enumerate().filter(|(k, _)| code >> (3 - k) & 1 == 1).map(|(_, w)| w).collect()
                    };
                }
            }
        }
    } else {
        if !long {
            return None;
        }
        let code = f.value(37, 40);
        let of = |v: u32| ["elt", "epirb", "plb"].get(v as usize).copied();
        // the second field begins with bits that never change where the format has them
        let offset = |lat: usize, lon: usize, minutes: usize| f.offset(lat, minutes).zip(f.offset(lon, minutes)).filter(|_| second);
        match code {
            0b0010..=0b0111 | 0b1100 | 0b1110 => {
                (m.beacon, m.owner) = match code {
                    0b0010 => (Some("epirb"), f.mmsi(41)),
                    0b0011 => (Some("elt"), f.icao(41)),
                    0b0100 => (Some("elt"), None),
                    0b0101 => (Some("elt"), f.operator(41)),
                    0b0110 => (Some("epirb"), None),
                    0b0111 => (Some("plb"), None),
                    0b1100 => (Some("epirb"), f.mmsi(41)),
                    _ => (None, None),
                };
                m.alert = match code {
                    0b1100 => "security",
                    0b1110 => "test",
                    _ => m.alert,
                };
                place = coarse(&f, (65, 75), (9, 10), 4.0).map(|p| p.moved(offset(113, 123, 5)));
                m.homing = second.then(|| f.bit(112));
            }
            0b1000 | 0b1010 | 0b1011 | 0b1111 => {
                m.beacon = of(match code {
                    0b1000 => 0,
                    0b1010 => 1,
                    0b1011 => 2,
                    _ => 3,
                });
                if code == 0b1111 {
                    m.alert = "test";
                }
                place = by_minutes(&f, (59, 72), 5, 2).map(|p| p.moved(offset(113, 120, 2).filter(|_| f.bit(110))));
                m.homing = second.then(|| f.bit(112));
            }
            0b1101 => {
                let kind = f.value(41, 42);
                let ship = f.value(43, 46) == 0b1111;
                m.beacon = if ship { of([1, 1, 2, 3][kind as usize]) } else { of(kind) };
                if kind == 3 {
                    m.alert = "test";
                }
                m.owner = if ship && m.beacon == Some("epirb") { f.mmsi(47) } else { None };
                place = coarse(&f, (67, 76), (8, 9), 2.0).map(|p| p.moved(offset(115, 124, 4)));
                m.homing = second.then(|| f.bit(108));
                m.acknowledged = second && (f.bit(111) || f.bit(112));
            }
            0b1001 => {
                m.beacon = Some("elt");
                let id = f.value(43, 66);
                m.owner = match f.value(41, 42) {
                    _ if id == 0 || id == 0xFF_FFFF => None,
                    0b00 => f.icao(43),
                    0b01 => f.operator(43),
                    0b10 => None,
                    _ => return None,
                };
                if id == 0 || id == 0xFF_FFFF {
                    m.alert = "test";
                }
                if f.value(67, 75) == 0b1_1111_1010 && f.value(76, 85) == 0b1_1_1111_1010 {
                    m.alert = "cancelled";
                } else {
                    let turning = f.value(113, 114) == 0;
                    place = coarse(&f, (67, 76), (8, 9), 2.0).map(|p| p.moved(offset(115, 124, 4).filter(|_| !turning)));
                    if second {
                        m.automatic = [Some(false), Some(true), Some(true), None][f.value(107, 108) as usize];
                        let step = f.value(109, 112) as usize;
                        m.altitude_m = (step < 15).then(|| (if step == 0 { 0 } else { STEPS_M[step - 1] }, STEPS_M.get(step).copied()));
                        if turning && f.value(115, 117) == 0 && !matches!(m.owner, Some(Owner::Icao(_))) {
                            // "ZLR" stands for nobody's
                            m.owner = f.operator(118).filter(|o| *o != Owner::Operator("ZLR".into())).or(m.owner);
                        }
                    }
                }
            }
            _ => return None,
        }
    }
    if self_test {
        m.alert = "self_test";
    }
    // an empty name says as little as none
    m.owner = m.owner.filter(|o| !matches!(o, Owner::CallSign(s) | Owner::Registration(s) if s.is_empty()));
    m.placed = place.is_some();
    if let Some(p) = place.filter(|_| m.beacon != Some("plb")) {
        m.lat = Some(if p.south { -p.lat } else { p.lat });
        m.lon = Some(if p.west { -p.lon } else { p.lon });
        m.within_m = Some(p.within_m);
    }
    Some(m)
}

// ---------- the signal ----------

/// A line that stood in one bin of the spectrum for a while.
struct Line {
    bin: usize,
    from: usize,
    to: usize,
    sum: f32,
}

/// The band around zero at 128–256 kS/s, or as it came if it was slower.
fn band(iq: &[Complex32], fs: f64, offset_hz: f64) -> (Vec<Complex32>, f64) {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let factor = (fs / 128e3).floor().max(1.0) as usize;
    if factor == 1 {
        return (x, fs);
    }
    let mut out = Vec::with_capacity(x.len() / factor + 1);
    ComplexDecimator::new(lowpass(taps_for(63, 1.024e6, fs) | 1, HALF_HZ + 4e3, fs), factor).process(&x, &mut out);
    (out, fs / factor as f64)
}

/// Lines that stand for at least 50 ms, the strongest first.
fn lines(x: &[Complex32], rate: f64) -> (Vec<Line>, usize) {
    let n = ((rate / 62.5) as usize).next_power_of_two();
    let hop = n / 2;
    let half = ((HALF_HZ / rate * n as f64) as usize).min(n / 2 - 1);
    let window: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()).collect();
    let fft = FftPlanner::new().plan_fft_forward(n);
    let mut buf = vec![Complex32::default(); n];
    let shortest = (0.05 * rate / hop as f64) as usize;
    let bins = 2 * half + 1;
    let mut open: Vec<Option<(usize, usize, f32)>> = vec![None; bins]; // from, last, sum
    let mut out = Vec::new();
    let mut close = |bin: usize, (from, last, sum): (usize, usize, f32)| {
        if last + 1 - from >= shortest {
            out.push(Line { bin, from, to: last + 1, sum });
        }
    };
    let frames = (x.len().max(n) - n) / hop + (x.len() >= n) as usize;
    let mut p = vec![0f32; bins];
    let mut sorted = p.clone();
    for t in 0..frames {
        for ((b, v), w) in buf.iter_mut().zip(&x[t * hop..]).zip(&window) {
            *b = v * w;
        }
        fft.process(&mut buf);
        for (k, v) in p.iter_mut().enumerate() {
            *v = buf[(k + n - half) % n].norm_sqr();
        }
        sorted.copy_from_slice(&p);
        let floor = *sorted.select_nth_unstable_by(bins / 2, f32::total_cmp).1;
        for (k, o) in open.iter_mut().enumerate() {
            if p[k] > 8.0 * floor {
                let r = o.get_or_insert((t, t, 0.0));
                *r = (r.0, t, r.2 + p[k] / floor.max(1e-30));
            } else if o.is_some_and(|r| r.1 + 1 < t) {
                close(k, o.take().expect("open"));
            }
        }
    }
    for (k, o) in open.into_iter().enumerate() {
        if let Some(r) = o {
            close(k, r);
        }
    }
    out.sort_by(|a, b| b.sum.total_cmp(&a.sum));
    (out, n)
}

/// What a burst's bits say: the first field, and the second one if it is whole.
struct Bits {
    at_s: f64,
    freq_hz: f64,
    self_test: bool,
    first: Vec<u8>,
    second: Option<Vec<u8>>,
}

/// The burst whose line stands near `hz` from `from` to `to` (samples).
fn burst(x: &[Complex32], rate: f64, hz: f64, from: usize, to: usize) -> Option<Bits> {
    let early = (0.03 * rate) as usize;
    let start = from.saturating_sub(early);
    let end = (from + ((LONGEST_S + 0.03) * rate) as usize).min(x.len());
    let mut y = x[start..end].to_vec();
    Mixer::new(hz, rate).process(&mut y);
    let factor = (rate / 12.5e3).floor().max(1.0) as usize;
    let mut z = Vec::new();
    ComplexDecimator::new(lowpass((factor * 8) | 1, 2.4e3, rate), factor).process(&y, &mut z);
    let r = rate / factor as f64;
    // the line's own frequency, from all of it: what the modulation leaves of the carrier keeps its phase
    let last = (to.min(end) - start).div_ceil(factor).min(z.len());
    let line = &z[(((from - start) / factor).min(last))..last];
    if line.len() < 256 {
        return None;
    }
    let size = (line.len() * 4).next_power_of_two();
    let mut s = line.to_vec();
    s.resize(size, Complex32::default());
    FftPlanner::new().plan_fft_forward(size).process(&mut s);
    let near = (50.0 / r * size as f64) as usize;
    let k = (0..=2 * near).max_by(|&a, &b| s[(a + size - near) % size].norm_sqr().total_cmp(&s[(b + size - near) % size].norm_sqr()))?;
    let fine = (k as f64 - near as f64) * r / size as f64;
    Mixer::new(fine, r).process(&mut z);
    // the phase over eight bits, in which each half of a bit makes up for the other, and the modulation across it
    let mut sums = vec![Complex32::default(); z.len() + 1];
    for (i, v) in z.iter().enumerate() {
        sums[i + 1] = sums[i] + v;
    }
    let reach = (4.0 * r / BAUD) as usize;
    let mut q = vec![0f64; z.len() + 1];
    for i in 0..z.len() {
        let m = sums[(i + reach).min(z.len())] - sums[i.saturating_sub(reach)];
        q[i + 1] = q[i] + if m.norm() > 0.0 { (z[i] * m.conj()).im as f64 / m.norm() as f64 } else { 0.0 };
    }
    let upto = |t: f64| {
        let t = t.clamp(0.0, z.len() as f64);
        let i = (t as usize).min(z.len() - 1);
        q[i] + (q[i + 1] - q[i]) * (t - i as f64)
    };
    // how far a bit is a one: high, then low
    let soft = |t: f64, bit: f64| 2.0 * upto(t + bit / 2.0) - upto(t) - upto(t + bit);
    let bit = r / BAUD;
    let sync = |t: f64, bit: f64, word: u32| {
        let (mut sum, mut square) = (0.0, 0.0);
        for k in 0..24 {
            let v = soft(t + k as f64 * bit, bit);
            sum += if word >> (23 - k) & 1 == 1 { v } else { -v };
            square += v * v;
        }
        sum / (24.0 * square).sqrt().max(1e-12)
    };
    let latest = ((early as f64 / factor as f64) + (CARRIER_S + 0.05) * r).min(z.len() as f64 - 106.0 * bit * 0.99);
    let (mut best, mut at, mut word) = (0.7, None, SYNC);
    let mut t = 0.0;
    while t < latest {
        for w in [SYNC, SELF_TEST] {
            let c = sync(t, bit, w);
            if c > best {
                (best, at, word) = (c, Some(t), w);
            }
        }
        t += bit / 16.0;
    }
    let at = at?;
    // the rate may be a hundredth off, a bit and a half at the end of a long message
    let mut top = (0.0, at, bit);
    for step in -12..=12 {
        let b = bit * (1.0 + step as f64 * 1e-3);
        for shift in -6..=6 {
            let t = at + shift as f64 * bit / 32.0;
            let open: f64 = (0..106).map(|k| soft(t + k as f64 * b, b).abs()).sum();
            if open > top.0 {
                top = (open, t, b);
            }
        }
    }
    let (_, t, b) = top;
    let sent = (((z.len() as f64 - t) / b + 0.1) as usize).min(144);
    let bits: Vec<u8> = (0..sent).map(|k| (soft(t + k as f64 * b, b) > 0.0) as u8).collect();
    if bits.len() < 106 || (0..24).filter(|&k| bits[k] as u32 != word >> (23 - k) & 1).count() > 2 {
        return None;
    }
    let mut first = bits[24..106].to_vec();
    if !correct(&mut first, BCH1, 21, 3) {
        return None;
    }
    let second = if first[0] == 1 {
        bits.get(106..144).map(<[u8]>::to_vec).and_then(|mut w| correct(&mut w, BCH2, 12, 2).then(|| w[..26].to_vec()))
    } else {
        bits.get(106..112).map(<[u8]>::to_vec)
    };
    first.truncate(61);
    Some(Bits { at_s: start as f64 / rate + t / r, freq_hz: hz + fine, self_test: word == SELF_TEST, first, second })
}

/// Lines worth a try: a strong beacon stands in many bins, and a receiver has lines of its own.
const TRIES: usize = 60;

/// The bursts in a capture around `center_hz`, in their order.
pub fn scan(iq: &[Complex32], fs: f64, center_hz: f64) -> Vec<Beacon> {
    if (MIDDLE_HZ - center_hz).abs() + HALF_HZ > fs / 2.0 {
        return Vec::new();
    }
    let (x, rate) = band(iq, fs, MIDDLE_HZ - center_hz);
    let (found, n) = lines(&x, rate);
    let hop = n / 2;
    let half = ((HALF_HZ / rate * n as f64) as usize).min(n / 2 - 1);
    let mut tried: Vec<(f64, usize, usize, bool)> = Vec::new();
    let mut out: Vec<Beacon> = Vec::new();
    for l in found {
        let hz = (l.bin as f64 - half as f64) * rate / n as f64;
        let (from, to) = (l.from * hop, l.to * hop + n);
        // the sidebands of one read already, and the next bins of one that was not
        if tried.iter().any(|&(at, a, b, read)| (hz - at).abs() < if read { 3e3 } else { 150.0 } && from < b && a < to) {
            continue;
        }
        if tried.len() >= TRIES {
            break;
        }
        let got = burst(&x, rate, hz, from, to);
        tried.push((hz, from, to, got.is_some()));
        let Some(b) = got else { continue };
        let Some(message) = parse(&b.first, b.second.as_deref(), b.self_test) else { continue };
        // a strong one can be read off its sidebands too, further out
        if !out.iter().any(|o| (o.at_s - b.at_s).abs() < 0.05 && o.message == message) {
            out.push(Beacon { at_s: b.at_s, freq_hz: MIDDLE_HZ + b.freq_hz, message });
        }
    }
    out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    out
}

/// For recognition: the beacons in a capture, if there were any.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    let all = scan(iq, fs, center_hz);
    let bursts = all.len() as u32;
    let mut beacons: Vec<Beacon> = Vec::new();
    for b in all {
        // the same one: on its frequency, from its country, with the same name
        let same = |o: &Beacon| (o.freq_hz - b.freq_hz).abs() < 200.0 && o.message.country == b.message.country && o.message.beacon == b.message.beacon;
        match beacons.iter_mut().find(|o| same(o)) {
            Some(o) => *o = b,
            None => beacons.push(b),
        }
    }
    (bursts > 0).then(|| Report { beacons, bursts, seconds: iq.len() as f64 / fs })
}

// ---------- synthetic bursts, for tests and the demo ----------

/// The demo's beacon, a yacht's EPIRB in its self-test, `t` seconds into a schedule that repeats every 50 s.
pub fn add_demo(x: &mut [Complex32], fs: f64, offset_hz: f64, t: f64) {
    let (first, second) = synth::ship(211_999_902, 54.7, 12.4);
    let bits = synth::bits(&first, &second, true);
    let mut at = 50.0 - t.rem_euclid(50.0);
    while at < x.len() as f64 / fs {
        synth::add(x, fs, offset_hz, (at * fs) as usize, &bits, 1e-4, 0.35);
        at += 50.0;
    }
}

pub mod synth {
    use super::*;

    /// Bits of a value, the highest first.
    pub fn field(v: u32, n: usize) -> Vec<u8> {
        (0..n).rev().map(|k| (v >> k & 1) as u8).collect()
    }

    /// The bits on the air for the 61 of the first field and the rest: 26 of a long message, 6 of a short one.
    pub fn bits(first: &[u8], rest: &[u8], self_test: bool) -> Vec<u8> {
        assert_eq!((first.len(), rest.len()), (61, if first[0] == 1 { 26 } else { 6 }));
        let with = |data: &[u8], generator, n: usize| {
            let mut w = data.to_vec();
            w.resize(data.len() + n, 0);
            field(remainder(&w, generator, n), n)
        };
        let mut b = field(if self_test { SELF_TEST } else { SYNC }, 24);
        b.extend_from_slice(first);
        b.extend(with(first, BCH1, 21));
        b.extend_from_slice(rest);
        if first[0] == 1 {
            b.extend(with(rest, BCH2, 12));
        }
        b
    }

    /// The first field of a ship's beacon with its MMSI and its place in a standard location message, and the second one.
    pub fn ship(mmsi: u32, lat: f64, lon: f64) -> (Vec<u8>, Vec<u8>) {
        let mut a = vec![1, 0];
        a.extend(field(mmsi / 1_000_000, 10));
        a.extend(field(0b0010, 4));
        a.extend(field(mmsi % 1_000_000, 20));
        a.extend(field(0, 4));
        let mut b = field(0b1101_1_1, 6);
        for (v, n) in [(lat, 9), (lon, 10)] {
            let near = (v.abs() * 4.0).round();
            a.push((v < 0.0) as u8);
            a.extend(field(near as u32, n));
            let off = ((v.abs() - near / 4.0) * 900.0).round() as i32; // steps of 4 s
            b.push((off >= 0) as u8);
            b.extend(field(off.unsigned_abs() / 15, 5));
            b.extend(field(off.unsigned_abs() % 15, 4));
        }
        (a, b)
    }

    /// Adds a burst that begins `at` samples into `x`: `rate_error` of the bit rate, edges of 150 µs.
    pub fn add(x: &mut [Complex32], fs: f64, offset_hz: f64, at: usize, bits: &[u8], rate_error: f64, amplitude: f32) {
        let half = fs / BAUD / 2.0 * (1.0 + rate_error);
        let carrier = CARRIER_S * fs;
        let level = |i: f64| {
            let k = ((i - carrier) / half).floor();
            if k < 0.0 {
                return 0.0;
            }
            match bits.get(k as usize / 2) {
                Some(&b) => if (b == 1) == (k as usize).is_multiple_of(2) { 1.1 } else { -1.1 },
                None => f64::NAN,
            }
        };
        let edge = 150e-6 * fs;
        let mut phase = 0f64;
        for (i, v) in x.iter_mut().skip(at).enumerate() {
            let to = level(i as f64);
            if to.is_nan() {
                break;
            }
            phase += (to - phase) * (2.0 / edge).min(1.0);
            let turn = (offset_hz * (at + i) as f64 / fs).fract() * std::f64::consts::TAU + phase;
            *v += Complex32::from_polar(amplitude, turn as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(s: &str) -> Vec<u8> {
        s.bytes().filter(|b| b"01".contains(b)).map(|b| b - b'0').collect()
    }

    /// The specification's example (annex B1): a float-free EPIRB of the United States with a serial number.
    const EXAMPLE: &str = "0101 0110 1110 0110 1000 0000 0100 0000 0000 0010 0010 0000 0010 0000 0000 1001 0110 0101 0101 0010 0101 0000";

    fn noise(n: usize, sigma: f32, seed: u64) -> Vec<Complex32> {
        let mut s = seed | 1;
        let mut u = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        (0..n)
            .map(|_| {
                let (r, a) = ((-2.0 * u().max(1e-300).ln()).sqrt(), std::f64::consts::TAU * u());
                Complex32::new((r * a.cos()) as f32 * sigma, (r * a.sin()) as f32 * sigma)
            })
            .collect()
    }

    /// Noise for a carrier of amplitude 1 at `cn0` dB over the noise of one hertz.
    fn sigma(fs: f64, cn0: f64) -> f32 {
        (fs / 10f64.powf(cn0 / 10.0) / 2.0).sqrt() as f32
    }

    #[test]
    fn the_codes_agree_with_the_specification() {
        let word = bits(EXAMPLE);
        assert_eq!(remainder(&word[..82], BCH1, 21), 0);
        let mut second = bits("10 0101 0111 0000 0000 0001 0111 0001 0101 0001");
        assert_eq!(remainder(&second, BCH2, 12), 0);
        let f = [vec![0; 82], second.clone()].concat();
        let p = by_minutes(&Fields(&f), (108, 120), 4, 4).unwrap();
        assert_eq!((p.lat, p.lon, p.south, p.west), (43.0 + 32.0 / 60.0, 1.0 + 28.0 / 60.0, false, false));
        for i in [3, 30] {
            second[i] ^= 1;
        }
        assert!(correct(&mut second, BCH2, 12, 2));
        assert_eq!(second, bits("10 0101 0111 0000 0000 0001 0111 0001 0101 0001"));
        let mut bad = word[..82].to_vec();
        for i in [0, 40, 81] {
            bad[i] ^= 1;
        }
        assert!(correct(&mut bad, BCH1, 21, 3));
        assert_eq!(bad, word[..82]);
    }

    #[test]
    fn the_example_reads_as_the_specification_says() {
        let b = bits(EXAMPLE);
        let m = parse(&b[..61], Some(&b[82..]), false).unwrap();
        assert_eq!((m.alert, m.beacon, m.country, m.homing, m.automatic), ("distress", Some("epirb"), 366, Some(true), Some(true)));
        assert!(m.owner.is_none() && m.emergency.is_empty() && !m.placed);
        assert_eq!(parse(&b[..61], Some(&b[82..]), true).unwrap().alert, "self_test");
    }

    /// The first field from its parts.
    fn first(parts: &[(u32, usize)]) -> Vec<u8> {
        let b: Vec<u8> = parts.iter().flat_map(|&(v, n)| synth::field(v, n)).collect();
        assert_eq!(b.len(), 61);
        b
    }

    fn code(c: char) -> u32 {
        (0..64).find(|&v| baudot(v) == Some(c)).unwrap()
    }

    #[test]
    fn owners_and_what_happened() {
        let name = |s: &str| s.chars().fold(0u64, |v, c| v << 6 | code(c) as u64);
        let two = |v: u64, n: usize| [((v >> 24) as u32, n - 24), (v as u32 & 0xFF_FFFF, 24)];
        // a ship on fire, by its MMSI
        let [a, b] = two(name("123456"), 36);
        let m = parse(&first(&[(0b01, 2), (257, 10), (0b010, 3), a, b, (code('0'), 6), (0, 2), (1, 2)]), Some(&[1, 1, 0, 0, 0, 1]), false).unwrap();
        assert_eq!((m.owner, m.emergency, m.automatic), (Some(Owner::Mmsi("257123456".into())), vec!["fire"], Some(true)));
        // a call sign with digits of its own
        let [a, b] = two(name("LDXY"), 24 + 1);
        let m = parse(&first(&[(0b01, 2), (257, 10), (0b110, 3), (a.0 << 23 | b.0 >> 1, 0), (name("LDXY") as u32, 24), (0x12A, 12), (code('0'), 6), (0, 4)]), None, false).unwrap();
        assert_eq!(m.owner, Some(Owner::CallSign("LDXY12".into())));
        // an aircraft, somebody hurt in it
        let [a, b] = two(name(" LN-XYZ"), 42);
        let m = parse(&first(&[(0b01, 2), (257, 10), (0b001, 3), a, b, (0, 2), (1, 2)]), Some(&[1, 0, 1, 1, 0, 0]), false).unwrap();
        assert_eq!((m.beacon, m.owner, m.emergency), (Some("elt"), Some(Owner::Registration("LN-XYZ".into())), vec!["fire", "medical"]));
        let m = parse(&first(&[(0b01, 2), (257, 10), (0b011, 3), (0b0110, 4), (0x47ABCD, 24), (0, 18)]), None, false).unwrap();
        assert_eq!(m.owner, Some(Owner::Icao("47ABCD".into())));
        // what no beacon sends
        assert!(parse(&first(&[(0b01, 2), (257, 10), (0b101, 3), (0, 24), (0, 22)]), None, false).is_none());
        assert!(parse(&first(&[(0b00, 2), (257, 10), (0b0010, 4), (0, 24), (0, 21)]), None, false).is_none());
    }

    #[test]
    fn a_person_gives_no_position() {
        let quarter = (0, 1);
        let f = first(&[(0b10, 2), (257, 10), (0b0111, 4), (0x123456, 24), quarter, (240, 9), quarter, (40, 10)]);
        let m = parse(&f, Some(&bits("110111 1 00001 0000 1 00001 0000")), false).unwrap();
        assert_eq!((m.beacon, m.placed, m.lat, m.lon, m.owner), (Some("plb"), true, None, None, None));
        // an unset one
        let f = first(&[(0b10, 2), (257, 10), (0b0111, 4), (0x123456, 24), quarter, (511, 9), quarter, (1023, 10)]);
        assert!(!parse(&f, None, false).unwrap().placed);
    }

    #[test]
    fn an_aircraft_in_trouble_and_its_cancellation() {
        let quiet = "01 0011 11 1 0001 0000 0 0010 0000";
        let f = first(&[(0b10, 2), (257, 10), (0b1001, 4), (0, 2), (0x47ABCD, 24), (1, 1), (20, 8), (0, 1), (300, 9)]);
        let m = parse(&f, Some(&bits(quiet)), false).unwrap();
        assert_eq!((m.owner, m.automatic, m.altitude_m), (Some(Owner::Icao("47ABCD".into())), Some(true), Some((1200, Some(1600)))));
        let (lat, lon) = (m.lat.unwrap(), m.lon.unwrap());
        assert!((lat + 10.0 + 1.0 / 60.0).abs() < 1e-9 && (lon - 150.0 + 2.0 / 60.0).abs() < 1e-9, "{lat} {lon}");
        let f = first(&[(0b10, 2), (257, 10), (0b1001, 4), (0, 2), (0x47ABCD, 24), (0b111111010, 9), (0b1111111010, 10)]);
        let m = parse(&f, Some(&bits("00111100 0 1111 0000 0 1111 0000")), false).unwrap();
        assert_eq!((m.alert, m.placed), ("cancelled", false));
    }

    fn ship() -> Vec<u8> {
        let (a, b) = synth::ship(257_123_456, -10.51, -120.26);
        synth::bits(&a, &b, false)
    }

    fn is_the_ship(b: &Beacon) {
        let m = &b.message;
        assert_eq!((m.alert, m.beacon, m.owner.clone()), ("distress", Some("epirb"), Some(Owner::Mmsi("257123456".into()))));
        assert!((m.lat.unwrap() + 10.51).abs() < 6e-4 && (m.lon.unwrap() + 120.26).abs() < 6e-4, "{m:?}");
        assert_eq!(m.within_m, Some(62));
    }

    #[test]
    fn a_weak_burst_off_the_middle_with_a_slow_clock() {
        // 38 dBHz: some 12 dB for a bit
        let fs = 2.4e6;
        for (seed, error) in [(1, 0.009), (2, -0.009), (3, 0.0)] {
            let mut x = noise((1.5 * fs) as usize, sigma(fs, 38.0), seed);
            synth::add(&mut x, fs, 406.0283e6 - 406.3e6, (0.4 * fs) as usize, &ship(), error, 1.0);
            let got = scan(&x, fs, 406.3e6);
            assert_eq!(got.len(), 1, "clock {error}");
            is_the_ship(&got[0]);
            assert!((got[0].freq_hz - 406.0283e6).abs() < 3.0 && (got[0].at_s - 0.56).abs() < 2e-3, "{:?}", got[0]);
        }
    }

    #[test]
    fn two_beacons_and_a_line_of_the_receivers_own() {
        let fs = 125e3;
        let mut x = noise((6.0 * fs) as usize, sigma(fs, 48.0), 9);
        synth::add(&mut x, fs, -25e3, (1.0 * fs) as usize, &ship(), 0.004, 1.0);
        let b = bits(EXAMPLE);
        synth::add(&mut x, fs, 28e3, (1.2 * fs) as usize, &synth::bits(&b[..61], &b[82..], true), -0.003, 4.0);
        for (i, v) in x.iter_mut().enumerate() {
            *v += Complex32::from_polar(0.7, (i as f32 * 0.31) % std::f32::consts::TAU);
        }
        let r = report(&x, fs, 406.05e6).unwrap();
        assert_eq!((r.bursts, r.beacons.len()), (2, 2));
        is_the_ship(&r.beacons[0]);
        assert_eq!((r.beacons[1].message.alert, r.beacons[1].message.country), ("self_test", 366));
    }

    #[test]
    fn a_burst_cut_off_at_either_end() {
        let fs = 250e3;
        let mut x = noise((2.0 * fs) as usize, sigma(fs, 45.0), 5);
        synth::add(&mut x, fs, 3e3, (1.0 * fs) as usize, &ship(), 0.0, 1.0);
        // without most of the bare carrier
        is_the_ship(&scan(&x[(1.14 * fs) as usize..], fs, 406.05e6)[0]);
        // without the second field: as far as the first one says
        let got = scan(&x[..(1.46 * fs) as usize], fs, 406.05e6);
        assert_eq!((got[0].message.within_m, got[0].message.lat), (Some(13890), Some(-10.5)));
    }

    #[test]
    fn noise_and_steady_lines_are_no_beacons() {
        let fs = 125e3;
        let mut x = noise((20.0 * fs) as usize, 1.0, 77);
        for (i, v) in x.iter_mut().enumerate() {
            *v += Complex32::from_polar(0.5, (i as f32 * 0.2) % std::f32::consts::TAU);
        }
        assert!(report(&x, fs, 406.05e6).is_none());
        // a band that isn't in the capture
        assert!(report(&x, fs, 405e6).is_none());
    }
}
