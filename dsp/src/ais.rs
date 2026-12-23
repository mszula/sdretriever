//! AIS, what ships say about themselves on 161.975 and 162.025 MHz (ITU-R M.1371): GMSK at 9600 bit/s in bursts of
//! 26.7 ms, 24 alternating bits and a flag, then HDLC as in AX.25 (NRZI, bit stuffing, CRC-16) around a message of
//! 6-bit letters and packed numbers. A system for the public: every ship sees every other.
//!
//! The FM discriminator's output is matched with the end of the training and the flag, which gives the time and the rough
//! frequency error. The bits are then read coherently, 3 dB better than from the discriminator: GMSK is close to two
//! interleaved streams of ±1 on the I and Q axes, so the squared signal shows the carrier's frequency and phase. Only a
//! message with a good CRC counts. Fields as gpsd's AIVDM description lists them.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::aprs::{fcs, nrzi_levels};
use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::receiver::to_if;

/// AIS 1 and AIS 2, the same all over the world.
pub const CHANNELS_HZ: [f64; 2] = [161.975e6, 162.025e6];
const BAUD: f64 = 9600.0;
const DEVIATION_HZ: f64 = 2400.0;
/// The end of the training sequence and the flag, in bits.
const SYNC: usize = 24;
/// Five slots, with the stuffing: the longest a message gets.
const MAX_BITS: usize = 1300;
/// How well the discriminator's output has to match the sync. Noise gets there a few times a second, and the CRC stops
/// it.
const MIN_MATCH: f32 = 0.55;
/// The carrier's phase is averaged over this many bits either way.
const PHASE_BITS: usize = 20;

// ---------- messages ----------

/// A message's bits, first to last.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn len(&self) -> usize {
        self.0.len() * 8
    }

    fn u(&self, at: usize, n: usize) -> u32 {
        (at..at + n).fold(0, |v, i| v << 1 | self.0.get(i / 8).map_or(0, |b| b >> (7 - i % 8) & 1) as u32)
    }

    fn i(&self, at: usize, n: usize) -> i32 {
        ((self.u(at, n) << (32 - n)) as i32) >> (32 - n)
    }

    /// 6-bit letters, up to the first @ (the filler), without the spaces after.
    fn text(&self, at: usize, letters: usize) -> Option<String> {
        let s: String = (0..letters)
            .map(|k| self.u(at + 6 * k, 6) as u8)
            .take_while(|&c| c != 0)
            .map(|c| if c < 32 { c + 64 } else { c } as char)
            .collect();
        let s = s.trim();
        (!s.is_empty()).then(|| s.to_string())
    }

    /// Latitude and longitude in units of 1/`per_min` minute; "not available" is outside the map.
    fn position(&self, at: usize, lon_bits: usize, per_min: f64) -> Option<(f64, f64)> {
        let lon = self.i(at, lon_bits) as f64 / per_min / 60.0;
        let lat = self.i(at + lon_bits, lon_bits - 1) as f64 / per_min / 60.0;
        (lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some((lat, lon))
    }

    /// Length and beam from the distances of the antenna to the bow, stern, port and starboard.
    fn size(&self, at: usize) -> (Option<u32>, Option<u32>) {
        let some = |v: u32| (v > 0).then_some(v);
        (some(self.u(at, 9) + self.u(at + 9, 9)), some(self.u(at + 18, 6) + self.u(at + 24, 6)))
    }
}

/// What one message says; a type of message fills in only its own fields.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Message {
    pub mmsi: u32,
    pub msg_type: u8,
    /// "A" (big ships), "B" (small ones), "base", "aton" (a buoy or a lighthouse) or "sar" (a rescue aircraft).
    pub kind: Option<&'static str>,
    pub name: Option<String>,
    pub callsign: Option<String>,
    pub imo: Option<u32>,
    /// Ship type, or for "aton" the type of the mark.
    pub ship_type: Option<u8>,
    pub length_m: Option<u32>,
    pub beam_m: Option<u32>,
    pub draught_m: Option<f64>,
    pub destination: Option<String>,
    /// Navigational status (0 under way, 1 at anchor, 5 moored...).
    pub status: Option<u8>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub speed_kn: Option<f64>,
    pub course: Option<f64>,
    pub heading: Option<u32>,
}

/// A message's octets (without the CRC). None for one of the wrong length for its type, or with an impossible sender.
pub fn parse(d: &[u8]) -> Option<Message> {
    let f = Fields(d);
    let mut m = Message { msg_type: f.u(0, 6) as u8, mmsi: f.u(8, 30), ..Default::default() };
    let right = match m.msg_type {
        1..=4 | 9 | 11 | 18 => f.len() == 168,
        5 => f.len() == 424,
        19 => f.len() == 312,
        21 => (272..=368).contains(&f.len()),
        24 => (160..=168).contains(&f.len()),
        27 => f.len() == 96 || f.len() == 168,
        // data for other ships, questions and answers: they only say that the sender is there
        6..=8 | 10 | 12..=17 | 20 | 22 | 23 | 25 | 26 => f.len() >= 72,
        _ => false,
    };
    if !right || !(1..=999_999_999).contains(&m.mmsi) {
        return None;
    }
    let place = |m: &mut Message, at: usize, bits: usize, per_min: f64| {
        if let Some((lat, lon)) = f.position(at, bits, per_min) {
            (m.lat, m.lon) = (Some(lat), Some(lon));
        }
    };
    let knots = |at: usize| Some(f.u(at, 10)).filter(|&v| v < 1023).map(|v| v as f64 / 10.0);
    let course = |at: usize| Some(f.u(at, 12)).filter(|&v| v < 3600).map(|v| v as f64 / 10.0);
    let heading = |at: usize| Some(f.u(at, 9)).filter(|&v| v < 360);
    let kind = |at: usize, n: usize| Some(f.u(at, n) as u8).filter(|&v| v > 0);
    match m.msg_type {
        1..=3 => {
            m.kind = Some("A");
            m.status = Some(f.u(38, 4) as u8).filter(|&v| v < 15);
            m.speed_kn = knots(50);
            place(&mut m, 61, 28, 1e4);
            (m.course, m.heading) = (course(116), heading(128));
        }
        4 => {
            m.kind = Some("base");
            place(&mut m, 79, 28, 1e4);
        }
        5 => {
            m.kind = Some("A");
            m.imo = Some(f.u(40, 30)).filter(|v| (1_000_000..=9_999_999).contains(v));
            (m.callsign, m.name) = (f.text(70, 7), f.text(112, 20));
            m.ship_type = kind(232, 8);
            (m.length_m, m.beam_m) = f.size(240);
            m.draught_m = Some(f.u(294, 8) as f64 / 10.0).filter(|&v| v > 0.0);
            m.destination = f.text(302, 20.min((f.len() - 302) / 6));
        }
        9 => {
            m.kind = Some("sar");
            m.speed_kn = Some(f.u(50, 10) as f64).filter(|&v| v < 1023.0);
            place(&mut m, 61, 28, 1e4);
            m.course = course(116);
        }
        18 | 19 => {
            m.kind = Some("B");
            m.speed_kn = knots(46);
            place(&mut m, 57, 28, 1e4);
            (m.course, m.heading) = (course(112), heading(124));
            if m.msg_type == 19 {
                m.name = f.text(143, 20);
                m.ship_type = kind(263, 8);
                (m.length_m, m.beam_m) = f.size(271);
            }
        }
        21 => {
            m.kind = Some("aton");
            m.ship_type = kind(38, 5);
            m.name = f.text(43, 20);
            place(&mut m, 164, 28, 1e4);
        }
        // class B in two parts: the name, then the rest
        24 if f.u(38, 2) == 0 => (m.kind, m.name) = (Some("B"), f.text(40, 20)),
        24 => {
            m.kind = Some("B");
            m.ship_type = kind(40, 8);
            m.callsign = f.text(90, 7);
            // a boat of a bigger ship gives the ship's number in place of its size
            if m.mmsi / 10_000_000 != 98 {
                (m.length_m, m.beam_m) = f.size(132);
            }
        }
        27 => {
            m.kind = Some("A");
            m.status = Some(f.u(40, 4) as u8).filter(|&v| v < 15);
            place(&mut m, 44, 18, 10.0);
            m.speed_kn = Some(f.u(79, 6) as f64).filter(|&v| v < 63.0);
            m.course = Some(f.u(85, 9) as f64).filter(|&v| v < 360.0);
        }
        _ => {}
    }
    Some(m)
}

// ---------- receiving ----------

/// The levels of the sync, ±1. NRZI starts either way up, so the match may come out negative.
fn sync_levels() -> [f32; SYNC] {
    // the training goes 0101..., and the flag is 01111110
    let bits = (0..16).map(|i| i % 2 == 1).chain((0..8).map(|i| (1..7).contains(&i)));
    let mut level = 1.0;
    let mut out = [0.0; SYNC];
    for (o, bit) in out.iter_mut().zip(bits) {
        if !bit {
            level = -level;
        }
        *o = level;
    }
    out
}

/// Bits between the opening flag and the next, with the stuffing out. None without a closing flag, or after an abort.
fn unstuff(levels: impl Iterator<Item = bool>, mut last: bool) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut n, mut ones) = (Vec::new(), 0u8, 0u32, 0u32);
    for l in levels {
        let bit = l == last;
        last = l;
        if bit {
            ones += 1;
            if ones > 6 {
                return None;
            }
        } else {
            let run = std::mem::take(&mut ones);
            if run == 6 {
                // the flag: its zero and six ones are in `acc` already, on top of whole octets
                return (n == 7).then_some(out);
            }
            if run == 5 {
                continue;
            }
        }
        acc = acc >> 1 | (bit as u8) << 7;
        n += 1;
        if n == 8 {
            out.push(acc);
            n = 0;
        }
    }
    None
}

/// One channel: IQ in, messages out.
pub struct Channel {
    mixer: Mixer,
    to_if: Vec<ComplexDecimator>,
    filter: ComplexDecimator,
    /// Samples per bit.
    spb: f64,
    rate: f64,
    prev: Complex32,
    /// The channel, the discriminator's output (1 for the full deviation), and the time (in samples) of their first.
    iq: Vec<Complex32>,
    level: Vec<f32>,
    from: u64,
    /// The sync as runs of one level: the sample after each run's last, and the level.
    sync: Vec<(usize, f64)>,
    buf: [Vec<Complex32>; 2],
    /// The discriminator's output over the first messages whose CRC held, for the eye.
    seen: Vec<Vec<f32>>,
}

impl Channel {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        let (to_if, rate) = to_if(fs);
        let spb = rate / BAUD;
        let levels = sync_levels();
        let mut sync: Vec<(usize, f64)> = Vec::new();
        for i in 0..(SYNC as f64 * spb) as usize {
            let l = levels[((i as f64 + 0.5) / spb) as usize] as f64;
            match sync.last_mut() {
                Some(run) if run.1 == l => run.0 = i + 1,
                _ => sync.push((i + 1, l)),
            }
        }
        Self {
            mixer: Mixer::new(offset_hz, fs),
            to_if,
            // the signal is about 12 kHz wide and a cheap receiver a few kHz off
            filter: ComplexDecimator::new(lowpass(63, 8_000.0, rate), 1),
            spb,
            rate,
            prev: Complex32::new(1.0, 0.0),
            iq: Vec::new(),
            level: Vec::new(),
            from: 0,
            sync,
            buf: Default::default(),
            seen: Vec::new(),
        }
    }

    /// New samples; the messages they completed (octets without the CRC), with the time each began.
    pub fn push(&mut self, iq: &[Complex32]) -> Vec<(f64, Vec<u8>)> {
        let [a, b] = &mut self.buf;
        a.clear();
        a.extend_from_slice(iq);
        self.mixer.process(a);
        for st in self.to_if.iter_mut() {
            b.clear();
            st.process(a, b);
            std::mem::swap(a, b);
        }
        b.clear();
        self.filter.process(a, b);
        let k = (self.rate / (2.0 * std::f64::consts::PI * DEVIATION_HZ)) as f32;
        self.iq.extend_from_slice(b);
        for &v in b.iter() {
            self.level.push((v * self.prev.conj()).arg() * k);
            self.prev = v;
        }
        // a message that starts now needs this much after it
        let room = ((SYNC + MAX_BITS) as f64 * self.spb) as usize + 4;
        let end = self.level.len().saturating_sub(room);
        let (out, seen) = self.search(end);
        self.keep(seen);
        self.level.drain(..end);
        self.iq.drain(..end);
        self.from += end as u64;
        out
    }

    /// What is left at the end of a capture.
    pub fn finish(&mut self) -> Vec<(f64, Vec<u8>)> {
        let n = self.level.len();
        let room = ((SYNC + MAX_BITS) as f64 * self.spb) as usize + 4;
        self.level.extend(vec![0.0; room]);
        self.iq.extend(vec![Complex32::default(); room]);
        let (out, seen) = self.search(n);
        self.keep(seen);
        out
    }

    fn keep(&mut self, seen: Vec<Vec<f32>>) {
        let room = 8usize.saturating_sub(self.seen.len());
        self.seen.extend(seen.into_iter().take(room));
    }

    /// Messages whose sync starts among the first `end` samples.
    fn search(&self, end: usize) -> (Vec<(f64, Vec<u8>)>, Vec<Vec<f32>>) {
        let mut out: Vec<(f64, Vec<u8>)> = Vec::new();
        let mut seen: Vec<Vec<f32>> = Vec::new();
        // sums from the start, of the level and of its square: a run's sum is then one subtraction
        let mut sums = Vec::with_capacity(self.level.len() + 1);
        sums.push((0.0f64, 0.0f64));
        for &v in &self.level {
            let (a, b) = sums[sums.len() - 1];
            sums.push((a + v as f64, b + (v * v) as f64));
        }
        let at = |i: usize| self.matched(&sums, i).0;
        let (mut before, mut now) = (0.0f32, at(0));
        let mut busy = 0;
        for i in 0..end {
            let next = at(i + 1);
            if i >= busy && now >= MIN_MATCH && now >= before && now > next {
                // the peak between the samples
                let bend = before - 2.0 * now + next;
                let peak = i as f64 + if bend < 0.0 { 0.5 * (before - next) / bend } else { 0.0 } as f64;
                let off = self.matched(&sums, i).1;
                let got = [0.0, -0.15, 0.15, -0.3, 0.3].iter().find_map(|d| self.read(peak + d * self.spb, off));
                if let Some(m) = got {
                    busy = i + ((SYNC + m.len() * 8) as f64 * self.spb) as usize;
                    seen.push(self.level[i.min(busy)..busy.min(self.level.len())].to_vec());
                    out.push(((self.from as f64 + peak) / self.rate, m));
                }
            }
            (before, now) = (now, next);
        }
        (out, seen)
    }

    /// How like the sync the samples from `i` on are, 0 to 1, whatever the level and the frequency error; and that
    /// error, in deviations.
    fn matched(&self, sums: &[(f64, f64)], i: usize) -> (f32, f32) {
        let n = self.sync[self.sync.len() - 1].0;
        let (x0, xx0) = sums[i];
        let (sx, sxx) = (sums[i + n].0 - x0, sums[i + n].1 - xx0);
        let (mut st, mut sxt, mut from, mut x) = (0.0, 0.0, 0, x0);
        for &(to, l) in &self.sync {
            st += l * (to - from) as f64;
            sxt += l * (sums[i + to].0 - x);
            (from, x) = (to, sums[i + to].0);
        }
        let n = n as f64;
        let (cov, var) = (sxt - sx * st / n, n - st * st / n);
        let d = (sxx - sx * sx / n) * var;
        if d > 0.0 { ((cov.abs() / d.sqrt()) as f32, ((sx - cov / var * st) / n) as f32) } else { (0.0, 0.0) }
    }

    /// The message whose sync starts at `start` (in samples), `off` deviations from the channel, if its CRC is good.
    fn read(&self, start: f64, off: f32) -> Option<Vec<u8>> {
        use std::f64::consts::PI;
        let bits = SYNC + MAX_BITS;
        let turn = -2.0 * PI * off as f64 * DEVIATION_HZ / self.rate;
        // each bit's end, where the phase has turned by a quarter: the signal there through a half-sine pulse, with the
        // quarters turned back, is ±1 on one axis and the bits beside it on the other
        let bit = |k: usize| {
            // the discriminator's sample i lies between the channel's i - 1 and i
            let t = start + (k + 1) as f64 * self.spb - 1.0;
            let (i, j) = ((t - self.spb).ceil().max(0.0) as usize, ((t + self.spb).floor() as usize).min(self.iq.len() - 1));
            let sum: Complex32 = (i..=j)
                .map(|n| self.iq[n] * Complex32::from_polar((PI * (n as f64 - t) / (2.0 * self.spb)).cos() as f32, (turn * (n as f64 - start)) as f32))
                .sum();
            match k % 4 {
                0 => sum,
                1 => Complex32::new(sum.im, -sum.re),
                2 => -sum,
                _ => Complex32::new(-sum.im, sum.re),
            }
        };
        let mut r: Vec<Complex32> = (0..SYNC + 180).map(bit).collect();
        // the squared signal is a tone at twice the frequency error that is left: up to 600 Hz of it, over one slot
        let tone = |w: f32| {
            let step = Complex32::from_polar(1.0, -w);
            r.iter().rev().fold(Complex32::default(), |acc, v| acc * step + v * v).norm_sqr()
        };
        let step = PI as f32 / (2 * r.len()) as f32;
        let most = (2.0 * 2.0 * PI * 600.0 / BAUD) as f32;
        let n = (most / step) as i32;
        let (best, c) = (-n..=n).map(|i| i as f32 * step).map(|w| (w, tone(w))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        let (l, h) = (tone(best - step), tone(best + step));
        let w = best + step * 0.5 * (l - h) / (l - 2.0 * c + h).min(-1e-12);
        let still = |k: usize| Complex32::from_polar(1.0, -0.5 * w * k as f32);
        r.iter_mut().enumerate().for_each(|(k, v)| *v *= still(k));
        // the phase, followed along the message; which way up is all the same to NRZI
        let mut sum: Complex32 = r[..PHASE_BITS].iter().map(|v| v * v).sum();
        let (mut phase, mut up) = (0.5 * sum.arg(), true);
        let mut levels = Vec::with_capacity(bits);
        for k in 0..bits {
            if let Some(v) = r.get(k + PHASE_BITS) {
                sum += v * v;
            }
            if k > PHASE_BITS {
                sum -= r[k - PHASE_BITS - 1] * r[k - PHASE_BITS - 1];
            }
            let half = 0.5 * sum.arg();
            phase = half + ((phase - half) / PI as f32).round() * PI as f32;
            let now = (r[k] * Complex32::from_polar(1.0, -phase)).re > 0.0;
            levels.push(now == up);
            up = now;
            if k == SYNC - 1 {
                // noise that looked like the sync seldom reads like it
                let same = levels.iter().zip(sync_levels()).filter(|&(&l, t)| l == (t > 0.0)).count();
                if (4..=SYNC - 4).contains(&same) {
                    return None;
                }
                r.extend((r.len()..bits).map(|k| bit(k) * still(k)));
            }
        }
        let last = levels[SYNC - 1];
        let d = unstuff(levels.into_iter().skip(SYNC), last)?;
        let n = d.len().checked_sub(2).filter(|&n| n >= 9)?;
        (fcs(&d[..n]) == u16::from_le_bytes([d[n], d[n + 1]])).then(|| d[..n].to_vec())
    }
}

// ---------- who is around ----------

#[derive(Clone, Debug, Default, Serialize)]
pub struct Ship {
    /// Everything heard so far, the newest of each.
    pub last: Message,
    pub messages: u32,
    pub first_s: f64,
    pub last_s: f64,
    /// (lat, lon), as it moves.
    pub trail: Vec<(f64, f64)>,
}

const TRAIL_KEEP: usize = 100;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    pub ships: Vec<Ship>,
    pub messages: u32,
    /// The GMSK of the messages whose CRC held (in `report`), for the card.
    #[serde(skip)]
    pub eye: Option<crate::constellation::Eye>,
}

impl Summary {
    pub fn add(&mut self, m: Message, t: f64) {
        // only a message about the sender itself puts it on the list: the others could be of any length, which makes them
        // the likeliest to come out of noise
        if m.kind.is_none() && !self.ships.iter().any(|s| s.last.mmsi == m.mmsi) {
            return;
        }
        self.messages += 1;
        let i = self.ships.iter().position(|s| s.last.mmsi == m.mmsi).unwrap_or_else(|| {
            self.ships.push(Ship { first_s: t, last: Message { mmsi: m.mmsi, ..Default::default() }, ..Default::default() });
            self.ships.len() - 1
        });
        let s = &mut self.ships[i];
        s.messages += 1;
        s.last_s = t;
        if let (Some(lat), Some(lon)) = (m.lat, m.lon) {
            // every hundred metres or so
            if s.trail.last().is_none_or(|p| (p.0 - lat).abs() > 0.001 || (p.1 - lon).abs() > 0.002) {
                s.trail.push((lat, lon));
                if s.trail.len() > TRAIL_KEEP {
                    s.trail.remove(0);
                }
            }
            // a position comes with its own speed and course, or without
            (s.last.speed_kn, s.last.course, s.last.heading) = (None, None, None);
        }
        let l = &mut s.last;
        l.msg_type = m.msg_type;
        macro_rules! keep { ($($f:ident),*) => { $(if m.$f.is_some() { l.$f = m.$f; })* } }
        keep!(kind, name, callsign, imo, ship_type, length_m, beam_m, draught_m, destination, status, lat, lon, speed_kn, course, heading);
    }
}

/// Both AIS channels of a stream tuned to `center_hz`.
pub struct Listener {
    /// Both channels at once, at about 200 kS/s: most of the work, so done once for the two.
    mixer: Mixer,
    front: Option<ComplexDecimator>,
    buf: [Vec<Complex32>; 2],
    channels: Vec<Channel>,
    fs: f64,
    samples: u64,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, center_hz: f64) -> Self {
        let k = (fs / 200e3) as usize;
        let front = (k > 1).then(|| ComplexDecimator::new(lowpass(8 * k + 1, fs / k as f64 * 0.42, fs), k));
        let channels = CHANNELS_HZ.iter().filter(|hz| (*hz - center_hz).abs() < 0.45 * fs).map(|hz| Channel::new(fs / k.max(1) as f64, hz - 162e6)).collect();
        Self { mixer: Mixer::new(162e6 - center_hz, fs), front, buf: Default::default(), channels, fs, samples: 0, summary: Summary::default() }
    }

    /// New samples; returns how many messages they completed.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let [a, b] = &mut self.buf;
        a.clear();
        a.extend_from_slice(iq);
        self.mixer.process(a);
        if let Some(d) = &mut self.front {
            b.clear();
            d.process(a, b);
            std::mem::swap(a, b);
        }
        let mut got: Vec<_> = self.channels.iter_mut().flat_map(|c| c.push(a)).filter_map(|(t, d)| Some((t, parse(&d)?))).collect();
        got.sort_by(|a, b| a.0.total_cmp(&b.0));
        let n = got.len();
        got.into_iter().for_each(|(t, m)| self.summary.add(m, t));
        n
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }
}

/// Ships in one capture around `center_hz`, on the AIS channels in a target `width_hz` wide at `offset_hz`, and the
/// nearest channel that had any. A sweep sees both channels as one signal, with its peak on either or between them.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64, offset_hz: f64, width_hz: f64) -> Option<(Summary, f64)> {
    let mut s = Summary::default();
    let mut heard: Option<f64> = None;
    let mut got = Vec::new();
    let (mut seen, mut spb) = (Vec::new(), 0.0);
    for hz in CHANNELS_HZ {
        let away = |hz: f64| (hz - center_hz - offset_hz).abs();
        if away(hz) > (width_hz / 2.0).max(10e3) || (hz - center_hz).abs() > 0.45 * fs {
            continue;
        }
        let mut c = Channel::new(fs, hz - center_hz);
        let mut found = c.push(iq);
        found.extend(c.finish());
        spb = c.spb;
        seen.append(&mut c.seen);
        let before = got.len();
        got.extend(found.iter().filter_map(|(t, d)| Some((*t, parse(d)?))));
        if got.len() > before && heard.is_none_or(|h| away(hz) < away(h)) {
            heard = Some(hz);
        }
    }
    got.sort_by(|a, b| a.0.total_cmp(&b.0));
    got.into_iter().for_each(|(t, m)| s.add(m, t));
    let seen: Vec<&[f32]> = seen.iter().map(Vec::as_slice).collect();
    s.eye = crate::constellation::eye("gmsk", &seen, spb, 0.4, Some(DEVIATION_HZ));
    heard.filter(|_| s.messages > 0).map(|hz| (s, hz))
}

// ---------- synthesis (tests and the demo) ----------

/// Packs a message's fields.
struct Bits(Vec<u8>);

impl Bits {
    fn new(msg_type: u32, mmsi: u32) -> Self {
        Self(Vec::new()).u(msg_type, 6).u(0, 2).u(mmsi, 30)
    }

    fn u(mut self, v: u32, n: usize) -> Self {
        self.0.extend((0..n).rev().map(|k| (v >> k & 1) as u8));
        self
    }

    fn text(self, s: &str, letters: usize) -> Self {
        (0..letters).fold(self, |b, k| b.u(s.as_bytes().get(k).map_or(0, |&c| if c >= 64 { c - 64 } else { c }) as u32, 6))
    }

    fn position(self, lat: f64, lon: f64) -> Self {
        self.u((lon * 6e5).round() as i32 as u32, 28).u((lat * 6e5).round() as i32 as u32, 27)
    }

    fn octets(self) -> Vec<u8> {
        self.0.chunks(8).map(|c| c.iter().enumerate().fold(0, |v, (i, b)| v | b << (7 - i))).collect()
    }
}

/// Position of a class A ship (message 1).
pub fn position_a(mmsi: u32, status: u32, lat: f64, lon: f64, speed_kn: f64, course: f64, heading: u32) -> Vec<u8> {
    let b = Bits::new(1, mmsi).u(status, 4).u(128, 8).u((speed_kn * 10.0) as u32, 10).u(1, 1).position(lat, lon);
    b.u((course * 10.0) as u32, 12).u(heading, 9).u(30, 6).u(0, 25).octets()
}

/// Name, size and voyage of a class A ship (message 5): two slots.
#[allow(clippy::too_many_arguments)]
pub fn voyage(mmsi: u32, imo: u32, callsign: &str, name: &str, ship_type: u32, size: [u32; 4], draught_m: f64, destination: &str) -> Vec<u8> {
    let b = Bits::new(5, mmsi).u(0, 2).u(imo, 30).text(callsign, 7).text(name, 20).u(ship_type, 8);
    let b = b.u(size[0], 9).u(size[1], 9).u(size[2], 6).u(size[3], 6).u(1, 4).u(0, 20);
    b.u((draught_m * 10.0) as u32, 8).text(destination, 20).u(0, 2).octets()
}

/// Position of a class B boat (message 18).
pub fn position_b(mmsi: u32, lat: f64, lon: f64, speed_kn: f64, course: f64) -> Vec<u8> {
    let b = Bits::new(18, mmsi).u(0, 8).u((speed_kn * 10.0) as u32, 10).u(1, 1).position(lat, lon);
    b.u((course * 10.0) as u32, 12).u(511, 9).u(30, 6).u(0, 29).octets()
}

/// The name of a class B boat (message 24, part A).
pub fn name_b(mmsi: u32, name: &str) -> Vec<u8> {
    Bits::new(24, mmsi).u(0, 2).text(name, 20).u(0, 8).octets()
}

/// A shore station (message 4) or a mark (message 21).
fn base(mmsi: u32, lat: f64, lon: f64) -> Vec<u8> {
    Bits::new(4, mmsi).u(2026, 14).u(12, 4).u(21, 5).u(12, 5).u(0, 12).u(1, 1).position(lat, lon).u(1, 4).u(0, 30).octets()
}

fn mark(mmsi: u32, kind: u32, name: &str, lat: f64, lon: f64) -> Vec<u8> {
    Bits::new(21, mmsi).u(kind, 5).text(name, 20).u(1, 1).position(lat, lon).u(0, 53).octets()
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }

    fn gauss(&mut self) -> f32 {
        (0..4).map(|_| self.next()).sum::<f32>() * 1.7
    }
}

/// A message (octets without the CRC) as a GMSK burst at `fs`, `offset_hz` off, its clock `ppm` fast.
pub fn burst(octets: &[u8], fs: f64, offset_hz: f64, ppm: f64) -> Vec<Complex32> {
    let mut d = octets.to_vec();
    d.extend(fcs(octets).to_le_bytes());
    // the training, a flag, the message and a flag; NRZI starts high
    let training: Vec<bool> = (0..24).map(|i| (i / 2) % 2 == 0).collect();
    let turned = training[23];
    let levels: Vec<f64> = training.into_iter().chain(nrzi_levels(&d, 1, 1).into_iter().map(|l| l == turned)).map(|l| if l { 1.0 } else { -1.0 }).collect();
    let spb = fs / (BAUD * (1.0 + ppm * 1e-6));
    // Gauss with BT 0.4: sigma = sqrt(ln 2) / (2 pi BT) of a bit
    let sigma = 2f64.ln().sqrt() / (2.0 * std::f64::consts::PI * 0.4);
    let step = |x: f64| 0.5 * (1.0 + libm_erf(x / (sigma * std::f64::consts::SQRT_2)));
    let mut phase = 0f64;
    (0..((levels.len() + 2) as f64 * spb) as usize)
        .map(|i| {
            let t = i as f64 / spb - 1.0;
            let k = t.floor() as i64;
            let f: f64 = (k - 2..=k + 2)
                .map(|j| levels[j.clamp(0, levels.len() as i64 - 1) as usize] * (step(t - j as f64) - step(t - j as f64 - 1.0)))
                .sum();
            phase += 2.0 * std::f64::consts::PI * (offset_hz + DEVIATION_HZ * f) / fs;
            // half a bit to come up and to go down
            let edge = (t + 1.0).min(levels.len() as f64 + 1.0 - t).clamp(0.0, 0.5) * 2.0;
            Complex32::from_polar(edge as f32, phase as f32)
        })
        .collect()
}

/// erf by Abramowitz and Stegun 7.1.26: within 2e-7.
fn libm_erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0 - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t + 0.254_829_592) * t * (-x * x).exp();
    y.copysign(x)
}

/// Bursts (start in seconds, carrier in Hz, octets) in noise, as a receiver tuned to `center_hz` hears them.
pub fn synth_capture(sent: &[(f64, f64, Vec<u8>)], seconds: f64, fs: f64, center_hz: f64, error_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut g = Lcg(seed);
    let mut out: Vec<Complex32> = (0..(seconds * fs) as usize).map(|_| Complex32::new(g.gauss(), g.gauss()) * noise * std::f32::consts::FRAC_1_SQRT_2).collect();
    for (t, hz, octets) in sent {
        let first = (t * fs) as usize;
        for (o, v) in out.iter_mut().skip(first).zip(burst(octets, fs, hz - center_hz + error_hz, 20.0)) {
            *o += v * 0.5;
        }
    }
    out
}

/// The demo's traffic around a place, from `t0` for `seconds`: a ferry, a cargo ship at anchor, a sailing boat, a shore
/// station and a buoy, all made up. One message a second, on the two channels in turn.
pub fn demo_messages(lat: f64, lon: f64, t0: f64, seconds: f64) -> Vec<(f64, f64, Vec<u8>)> {
    let east = |km: f64| km / (111.32 * lat.to_radians().cos());
    (t0.ceil() as u64..(t0 + seconds).ceil() as u64)
        .filter(|&k| k as f64 - t0 + 0.06 < seconds)
        .map(|k| {
            let t = k as f64;
            // 18 knots north-east, back at the start after 20 minutes
            let run = (t % 1200.0) * 18.0 * 0.514_444 / 1000.0 * std::f64::consts::FRAC_1_SQRT_2;
            let boat = (t % 1200.0) * 5.2 * 0.514_444 / 1000.0;
            let octets = match k % 8 {
                0 | 4 => position_a(261_999_901, 0, lat + (run - 3.0) / 111.13, lon + east(run - 6.0), 18.0, 45.0, 44),
                1 => voyage(261_999_901, 9_999_993, "SDR01", "DEMO FERRY", 60, [120, 30, 12, 13], 5.8, "DEMO ISLAND"),
                2 | 6 => position_b(211_999_902, lat - 2.0 / 111.13, lon + east(4.0 - boat), 5.2, 270.0),
                3 => name_b(211_999_902, "RETRIEVER"),
                5 => position_a(538_999_903, 1, lat + 5.0 / 111.13, lon + east(5.5), 0.0, 0.0, 210),
                7 if k % 16 == 7 => voyage(538_999_903, 9_999_981, "V7SDR", "DEMO TRADER", 70, [150, 25, 14, 14], 9.1, "PORT RETRIEVER"),
                _ if k % 32 == 15 => base(2_619_999, lat + 1.0 / 111.13, lon - east(1.0)),
                _ => mark(992_619_999, 14, "DEMO BUOY", lat + 3.0 / 111.13, lon + east(2.0)),
            };
            (t - t0, CHANNELS_HZ[(k % 2) as usize], octets)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(x: &[Complex32], fs: f64, center: f64) -> Summary {
        let mut l = Listener::new(fs, center);
        x.chunks(1 << 17).for_each(|c| {
            l.push(c);
        });
        l.push(&vec![Complex32::default(); (fs * 0.2) as usize]);
        l.summary
    }

    #[test]
    fn a_sentence_everyone_quotes_parses() {
        // gpsd's example, "!AIVDM,1,1,,B,177KQJ5000G?tO`K>RA1wUbN0TKH,0*5C"
        let armored = b"177KQJ5000G?tO`K>RA1wUbN0TKH";
        let bits = armored.iter().fold(Bits(Vec::new()), |b, &c| b.u(if c >= 96 { c - 56 } else { c - 48 } as u32, 6));
        let m = parse(&bits.octets()).unwrap();
        assert_eq!((m.msg_type, m.mmsi, m.status, m.speed_kn, m.course, m.heading), (1, 477_553_000, Some(5), Some(0.0), Some(51.0), Some(181)));
        assert!((m.lat.unwrap() - 47.582_833).abs() < 1e-5 && (m.lon.unwrap() + 122.345_833).abs() < 1e-5, "{m:?}");
    }

    #[test]
    fn a_harbour_on_both_channels() {
        let (fs, center) = (2.0e6, 162.3e6);
        let sent = demo_messages(10.0, -20.0, 0.0, 16.0);
        // a receiver 1.2 kHz off
        let x = synth_capture(&sent, 16.0, fs, center, 1200.0, 0.35, 3);
        let s = heard(&x, fs, center);
        assert_eq!(s.messages as usize, sent.len(), "{s:?}");
        let ferry = &s.ships.iter().find(|s| s.last.mmsi == 261_999_901).unwrap().last;
        assert_eq!((ferry.name.as_deref(), ferry.callsign.as_deref(), ferry.destination.as_deref()), (Some("DEMO FERRY"), Some("SDR01"), Some("DEMO ISLAND")));
        assert_eq!((ferry.imo, ferry.ship_type, ferry.length_m, ferry.beam_m, ferry.draught_m), (Some(9_999_993), Some(60), Some(150), Some(25), Some(5.8)));
        assert_eq!((ferry.kind, ferry.speed_kn, ferry.course, ferry.heading), (Some("A"), Some(18.0), Some(45.0), Some(44)));
        let boat = &s.ships.iter().find(|s| s.last.mmsi == 211_999_902).unwrap().last;
        assert_eq!((boat.kind, boat.name.as_deref(), boat.heading), (Some("B"), Some("RETRIEVER"), None));
        assert!((boat.lat.unwrap() - (10.0 - 2.0 / 111.13)).abs() < 1e-4);
        assert!(s.ships.iter().any(|s| s.last.kind == Some("base")));
    }

    #[test]
    fn a_mark_and_one_capture() {
        let (fs, center) = (2.4e6, 161.8e6);
        let sent = [(0.2, CHANNELS_HZ[0], mark(992_619_999, 14, "DEMO BUOY", 1.5, 2.5))];
        let x = synth_capture(&sent, 0.25, fs, center, -900.0, 0.3, 5);
        // the burst ends with the capture, and the detector puts the channel a little off
        let (s, hz) = report(&x, fs, center, 177e3, 20e3).unwrap();
        assert_eq!(hz, CHANNELS_HZ[0]);
        assert_eq!((s.ships[0].last.kind, s.ships[0].last.name.as_deref()), (Some("aton"), Some("DEMO BUOY")));
        assert!(report(&x, fs, center, 226e3, 20e3).is_none());
        // a sweep's target: wide, and with its peak beside the channel or by the other one
        for (off, w) in [(131e3, 250e3), (229e3, 250e3)] {
            assert_eq!(report(&x, fs, center, off, w).map(|(r, hz)| (r.messages, hz)), Some((s.messages, CHANNELS_HZ[0])));
        }
        // GMSK's deviation is a quarter of the bit rate
        let e = s.eye.as_ref().expect("eye");
        assert!((e.deviation_hz.unwrap() / 2400.0 - 1.0).abs() < 0.03, "{e:?}");
        assert!(e.error < 0.1, "{}", e.error);
        // ships on both: the nearest channel names the frequency, and every message counts
        let both = synth_capture(&demo_messages(52.0, 21.0, 300.6, 2.5), 2.5, fs, center, 0.0, 0.05, 4);
        for (off, hz) in [(150e3, CHANNELS_HZ[0]), (240e3, CHANNELS_HZ[1])] {
            assert_eq!(report(&both, fs, center, off, 250e3).map(|(r, hz)| (r.messages, hz)), Some((3, hz)));
        }
        assert!(report(&both, fs, center, 600e3, 250e3).is_none());
    }

    #[test]
    fn noise_and_packet_radio_are_not_ships() {
        let (fs, center) = (500e3, 162.0e6);
        let x = synth_capture(&[], 20.0, fs, center, 0.0, 0.5, 7);
        assert_eq!(heard(&x, fs, center).messages, 0);
        let cs8 = crate::aprs::synth_capture(10.0, 20.0, 0.0, 6.0, fs, 25e3, 3);
        assert_eq!(heard(&crate::filter::cs8_to_complex(&cs8), fs, center).messages, 0);
    }

    #[test]
    #[ignore = "prints how long a minute of noise takes"]
    fn speed() {
        let fs = 2.0e6;
        let x = synth_capture(&[], 2.0, fs, 162.3e6, 0.0, 0.5, 7);
        let mut l = Listener::new(fs, 162.3e6);
        let t = std::time::Instant::now();
        (0..30).for_each(|_| {
            l.push(&x);
        });
        println!("60 s at 2 MS/s in {:.2} s, {} messages", t.elapsed().as_secs_f64(), l.summary.messages);
    }

    #[test]
    #[ignore = "prints how many messages survive the noise"]
    fn sensitivity() {
        let fs = 480e3;
        for noise in [1.0f32, 1.3, 1.6, 1.8, 2.0, 2.2, 2.5] {
            let sent: Vec<_> = (0..100).map(|k| (0.05 + 0.06 * k as f64, CHANNELS_HZ[0], position_a(261_000_000 + k, 0, 10.0, 20.0, 9.0, 80.0, 80))).collect();
            let s = heard(&synth_capture(&sent, 6.2, fs, 161.95e6, 700.0, noise, 9), fs, 161.95e6);
            // the signal's power is 1/4; the noise in the 12.5 kHz of the channel
            let snr = 10.0 * (0.25 / (noise as f64).powi(2) * fs / 12_500.0).log10();
            println!("SNR {snr:.1} dB in 12.5 kHz: {} of 100", s.messages);
        }
    }
}
