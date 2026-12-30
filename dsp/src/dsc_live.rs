//! The calls of ships (DSC, `dsc.rs`) while a radio stays with them: on medium and short waves, where they are heard from
//! hundreds and thousands of kilometres, and on VHF channel 70. After ITU-R M.493 (the calls) and M.541 (the frequencies).
//!
//! Below 30 MHz it is 100 bit/s, the carrier moving by 170 Hz, B (0) the higher one. A call begins with a pattern of dots,
//! 2 s of it when ships are called, which scan several channels; then twelve known characters that say where each of the
//! others is, and the call itself, 4 to 7 s. Each character is sent twice, the second time 400 ms later.
//!
//! The way in: the strength of tones 17 Hz apart over a bit (`tones.rs`), the known characters found at each frequency and
//! time, both copies of a character added up and the symbol out of 128 that is nearest to the sum. A call counts when its
//! error-check character agrees. That character could also tell what a lost one was, but some of the calls mended so were
//! wrong ones, and somebody may call for help in them.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::dsc::{self, CHANNEL_HZ, Call, DX_PHASING, EOS, FORMATS, MAX_CHARS, bits_of, parse, scan};
use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::tones::{Path, Station, Tones, synth};

/// Where ships and coast stations call on medium and short waves: for distress and safety, then the ships' and the coast
/// stations' frequencies for other calls.
const DISTRESS_HZ: [f64; 6] = [2187.5e3, 4207.5e3, 6312e3, 8414.5e3, 12_577e3, 16_804.5e3];
const CALLING_HZ: [f64; 2] = [2177e3, 2189.5e3];
/// On short waves there are three of each, half a kilohertz apart, from these on.
const THREE_FROM_HZ: [f64; 16] = [
    4208e3, 4219.5e3, 6312.5e3, 6331e3, 8415e3, 8436.5e3, 12_577.5e3, 12_657e3, 16_805e3, 16_903e3, 18_898.5e3, 19_703.5e3, 22_374.5e3, 22_444e3,
    25_208.5e3, 26_121e3,
];

/// Channels no further apart than this are brought down together, to about this rate.
const TOGETHER_HZ: f64 = 40e3;
const TOGETHER_RATE: f64 = 96e3;

/// How much of the tones' strength is kept: the longest call and its beginning, s.
const KEPT_S: f64 = 14.0;
/// How often a call is looked for, s.
const LOOK_S: f64 = 0.5;
/// Times in a bit that are tried.
const PHASES: usize = 8;
/// Bits from the first known character to the end of the last, and that many of them are known.
const BEGINNING: usize = 160;
/// How well they have to fit, 1 when all is clean. Noise gives 0.1, give or take.
const FITS: f32 = 0.45;
/// How far the runner-up of each character has to be, 4 when all is clean.
const CLEAR: f32 = 0.1;
/// So many characters may be less clear than that, as in a fade, when the check agrees and nothing else that would agree
/// with it is nearer than this.
const UNCLEAR: usize = 2;
const SURE: f32 = 0.2;

/// The known bits: 1 for B, −1 for Y, 0 where one isn't known.
const KNOWN: [f32; BEGINNING] = known();

const fn known() -> [f32; BEGINNING] {
    let (mut out, mut k) = ([0.0; BEGINNING], 0);
    while k < BEGINNING {
        let (pair, place) = (k / 20, k % 20);
        // eight of them count down in the second places, and six are the same in the first
        let symbol = if place >= 10 { Some(111 - pair as u8) } else if pair < 6 { Some(DX_PHASING) } else { None };
        if let Some(symbol) = symbol {
            out[k] = if bits_of(symbol)[place % 10] == 0 { 1.0 } else { -1.0 };
        }
        k += 1;
    }
    out
}

/// A call's beginning.
#[derive(Clone, Copy, Debug)]
struct Begun {
    tone: usize,
    /// The sample at which its first known bit ends.
    at: f64,
    /// How well it fits times how strong it is, and what both tones come to.
    score: f32,
    level: f32,
}

enum Reading {
    /// The rest hasn't come yet.
    Coming,
    Lost,
    /// The call, and the sample at which it ended.
    Whole(Box<Call>, f64),
}

struct Channel {
    hz: f64,
    air: Tones,
    looked: f64,
    begun: Vec<Begun>,
}

impl Channel {
    fn push(&mut self, iq: &[Complex32], out: &mut Vec<Call>) {
        for part in iq.chunks(self.air.piece) {
            self.air.push(part);
            if self.air.now() as f64 - self.looked - BEGINNING as f64 * self.air.bit > LOOK_S * self.air.rate {
                self.look();
                self.read_all(out);
            }
            self.air.keep(KEPT_S);
        }
    }

    /// Looks for the known characters that have all come since the last time.
    fn look(&mut self) {
        let bit = self.air.bit;
        let from = self.looked;
        let starts = ((self.air.now() as f64 - 2.0 - from) / bit) as usize - BEGINNING;
        self.looked += starts as f64 * bit;
        let near = 0.75 * BEGINNING as f64 * bit;
        for tone in 0..self.air.places() {
            for phase in 0..PHASES {
                let at = |k: usize| from + (k as f64 + phase as f64 / PHASES as f64) * bit;
                let raw: Vec<(f32, f32)> = (0..starts + BEGINNING - 1).map(|k| self.air.pair(tone, at(k))).collect();
                for k in 0..starts {
                    let part = &raw[k..k + BEGINNING];
                    let level = part.iter().map(|v| v.1).sum::<f32>() / BEGINNING as f32;
                    let (mut sum, mut size) = (0f32, 1e-12f32);
                    for (v, known) in part.iter().zip(&KNOWN) {
                        let more = v.0 / v.1.max(level).max(1e-12);
                        sum += more * known;
                        size += (more * known).abs();
                    }
                    if sum < FITS * size {
                        continue;
                    }
                    let one = Begun { tone, at: at(k), score: sum / size * part.iter().map(|v| v.0.abs()).sum::<f32>(), level };
                    // a character or two aside it fits too, though less
                    match self.begun.iter_mut().find(|b| (b.at - one.at).abs() < near) {
                        Some(b) if b.score < one.score => *b = one,
                        Some(_) => {}
                        None => self.begun.push(one),
                    }
                }
            }
        }
    }

    fn read_all(&mut self, out: &mut Vec<Call>) {
        let mut done = 0.0f64;
        let mut begun = std::mem::take(&mut self.begun);
        begun.sort_by(|a, b| a.at.total_cmp(&b.at));
        begun.retain(|b| {
            if b.at < done {
                return false;
            }
            match self.read(b) {
                Reading::Coming => true,
                Reading::Lost => false,
                Reading::Whole(call, end) => {
                    done = end;
                    out.push(*call);
                    false
                }
            }
        });
        self.begun = begun;
    }

    /// The call that begins at `b`, as far as it has come.
    fn read(&self, b: &Begun) -> Reading {
        let bit = self.air.bit;
        // the ten bits of a place, added to `sum`: the first copy of character `d` is in place 2d, the second in 2d + 5
        let add = |sum: &mut [f32; 10], place: usize| {
            let from = b.at + (10 * place) as f64 * bit;
            for (k, s) in sum.iter_mut().enumerate() {
                let (more, both) = self.air.pair(b.tone, from + k as f64 * bit);
                *s += more / both.max(b.level).max(1e-12);
            }
        };
        let come = |place: usize| b.at + (10 * (place + 1)) as f64 * bit + 2.0 < self.air.now() as f64;
        let character = |d: usize| {
            let mut sum = [0f32; 10];
            add(&mut sum, 2 * d);
            add(&mut sum, 2 * d + 5);
            sum
        };
        if !come(2 * 7 + 5) {
            return Reading::Coming;
        }
        // the kind of call is sent four times
        let mut sum = [0f32; 10];
        [12, 14, 17, 19].iter().for_each(|&place| add(&mut sum, place));
        let (format, clear) = nearest(&sum, FORMATS);
        if clear < CLEAR {
            return Reading::Lost;
        }
        let (mut heard, mut unclear) = (Vec::new(), 0);
        let eos = loop {
            let d = 8 + heard.len();
            if heard.len() > MAX_CHARS || unclear > UNCLEAR {
                return Reading::Lost;
            }
            if !come(2 * d + 5) {
                return Reading::Coming;
            }
            let sum = character(d);
            let (c, clear) = nearest(&sum, 0..=127);
            if clear < CLEAR {
                unclear += 1;
            } else if EOS.contains(&c) {
                break c;
            }
            heard.push(sum);
        };
        let check = 9 + heard.len();
        if !come(2 * check + 5) {
            return Reading::Coming;
        }
        heard.push(character(check));
        let mut content: Vec<u8> = heard.iter().map(|v| nearest(v, 0..=127).0).collect();
        if content.iter().fold(format ^ eos, |a, c| a ^ c) != 0 || (unclear > 0 && runner_up(&heard, &content) < SURE) {
            return Reading::Lost;
        }
        content.pop();
        let end = b.at + (10 * (2 * check + 6)) as f64 * bit;
        match parse(format, &content, eos) {
            Some(call) => {
                let at_s = (b.at - bit) / self.air.rate - self.air.late_s;
                Reading::Whole(Box::new(Call { at_s, hz: self.hz, ..call }), end)
            }
            None => Reading::Lost,
        }
    }
}

/// How far from what was heard the next characters are that agree with the check too. It is the sum of all without
/// carrying, so two of them are other ones, by the same bits.
fn runner_up(heard: &[[f32; 10]], read: &[u8]) -> f32 {
    let further = |x: u8| {
        let (mut least, mut next) = (f32::MAX, f32::MAX);
        for (v, &c) in heard.iter().zip(read) {
            let by = (fits(v, c) - fits(v, c ^ x)) / 2.0;
            (least, next) = if by < least { (by, least) } else { (least, next.min(by)) };
        }
        least + next
    };
    (1..128).map(further).fold(f32::MAX, f32::min)
}

/// How well ten bits fit a symbol.
fn fits(bits: &[f32; 10], symbol: u8) -> f32 {
    bits_of(symbol).iter().zip(bits).map(|(b, v)| if *b == 0 { *v } else { -v }).sum()
}

/// The symbol nearest to ten bits, and how far the runner-up is.
fn nearest(bits: &[f32; 10], of: impl IntoIterator<Item = u8>) -> (u8, f32) {
    let (mut best, mut second) = ((0, f32::MIN), f32::MIN);
    for symbol in of {
        let fits = fits(bits, symbol);
        if fits > best.1 {
            second = best.1;
            best = (symbol, fits);
        } else {
            second = second.max(fits);
        }
    }
    (best.0, (best.1 - second) / 2.0)
}

/// Channels near each other, brought down together.
struct Group {
    mixer: Mixer,
    down: ComplexDecimator,
    channels: Vec<Channel>,
}

/// Channel 70, its last second and a half, and when it was read.
struct Vhf {
    mixer: Mixer,
    down: ComplexDecimator,
    rate: f64,
    x: Vec<Complex32>,
    gone: u64,
    read: u64,
}

const VHF_KEPT_S: f64 = 1.6;

impl Vhf {
    fn push(&mut self, iq: &[Complex32], out: &mut Vec<Call>) {
        let mut x = iq.to_vec();
        self.mixer.process(&mut x);
        self.down.process(&x, &mut self.x);
        let now = self.gone + self.x.len() as u64;
        if ((now - self.read) as f64) < LOOK_S * self.rate {
            return;
        }
        self.read = now;
        for c in scan(&self.x, self.rate, 0.0) {
            let call = Call { at_s: c.at_s + self.gone as f64 / self.rate, ..c };
            if !out.iter().any(|o| o.hz == CHANNEL_HZ && (o.at_s - call.at_s).abs() < 0.1) {
                out.push(call);
            }
        }
        let extra = self.x.len().saturating_sub((VHF_KEPT_S * self.rate) as usize);
        self.x.drain(..extra);
        self.gone += extra as u64;
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// The latest at the end; their times in seconds of the stream.
    pub calls: Vec<Call>,
    /// The channels that are listened to.
    pub channels: Vec<f64>,
}

/// More calls than this are not kept: they are the app's by then.
const MOST: usize = 60;

/// Every channel of calls in a stream, listened to at once.
pub struct Listener {
    fs: f64,
    samples: u64,
    groups: Vec<Group>,
    vhf: Option<Vhf>,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, center_hz: f64) -> Self {
        let within = |hz: &f64| (hz - center_hz).abs() < 0.46 * fs;
        let three = THREE_FROM_HZ.iter().flat_map(|hz| [0.0, 500.0, 1000.0].map(|more| hz + more));
        let mut channels: Vec<f64> = DISTRESS_HZ.into_iter().chain(CALLING_HZ).chain(three).filter(within).collect();
        channels.sort_by(f64::total_cmp);
        let mut near: Vec<Vec<f64>> = Vec::new();
        for &hz in &channels {
            match near.last_mut() {
                Some(g) if hz - g[0] < TOGETHER_HZ => g.push(hz),
                _ => near.push(vec![hz]),
            }
        }
        let down = |hz: f64, about: f64| {
            let step = ((fs / about).floor() as usize).max(1);
            let rate = fs / step as f64;
            let taps = lowpass(8 * step, 0.5 * rate, fs);
            let late = (taps.len() - 1) as f64 / 2.0 / fs;
            (Mixer::new(hz - center_hz, fs), ComplexDecimator::new(taps, step), rate, late)
        };
        let group = |hz: &Vec<f64>| {
            let middle = (hz[0] + hz[hz.len() - 1]) / 2.0;
            let (mixer, down, rate, late) = down(middle, TOGETHER_RATE);
            let one = |&hz: &f64| {
                let mut air = Tones::new(rate, middle, hz);
                air.late_s += late;
                Channel { hz, air, looked: 0.0, begun: Vec::new() }
            };
            Group { mixer, down, channels: hz.iter().map(one).collect() }
        };
        let vhf = (within(&CHANNEL_HZ) && fs > 40e3).then(|| {
            let (mixer, down, rate, _) = down(CHANNEL_HZ, 48e3);
            Vhf { mixer, down, rate, x: Vec::new(), gone: 0, read: 0 }
        });
        let groups = near.iter().map(group).collect();
        channels.extend(vhf.as_ref().map(|_| CHANNEL_HZ));
        Self { fs, samples: 0, groups, vhf, summary: Summary { calls: Vec::new(), channels } }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    /// New samples; returns how many calls there are in all so far.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let calls = &mut self.summary.calls;
        for part in iq.chunks((self.fs / 4.0) as usize) {
            for g in &mut self.groups {
                let mut x = part.to_vec();
                g.mixer.process(&mut x);
                let mut low = Vec::new();
                g.down.process(&x, &mut low);
                g.channels.iter_mut().for_each(|c| c.push(&low, calls));
            }
            if let Some(v) = &mut self.vhf {
                v.push(part, calls);
            }
        }
        calls.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
        calls.drain(..calls.len().saturating_sub(MOST));
        calls.len()
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A call as medium and short waves carry it, 1 for the higher tone; `long`: with the 2 s of dots that ships need.
pub fn transmission(info: &[u8], long: bool) -> Vec<u8> {
    let dots = (0..if long { 180 } else { 0 }).map(|i| (i % 2) as u8);
    dots.chain(dsc::transmission(info)).map(|b| 1 - b).collect()
}

/// Characters of a frequency proposed, in hundreds of Hz.
fn frequency(hz: f64) -> [u8; 3] {
    let n = (hz / 100.0).round() as u32;
    [n / 10_000, n / 100 % 100, n % 100].map(|v| v as u8)
}

/// What the demo hears around `center_hz` in the `seconds` from `start_s` on: the calls of `dsc::add_demo` on channel 70,
/// or on medium and short waves, every minute, a coast station's warning to all ships, a ship that tests with it and its
/// answer, and a ship in distress on the channel for that; then a routine call. The numbers are made up. In pieces of
/// whole seconds a bit is never cut.
pub fn demo(start_s: f64, seconds: f64, fs: f64, center_hz: f64) -> Vec<Complex32> {
    let path = Path { noise: 0.1, off_hz: 11.0, ..Path::default() };
    let within = |hz: &f64| (hz - center_hz).abs() < 0.46 * fs;
    let coast = "002619999";
    let distress = |at_s: f64, info: Vec<u8>, power: f32| DISTRESS_HZ.iter().copied().find(within).map(|hz| (at_s, hz, info, power));
    let others = CALLING_HZ.into_iter().chain(THREE_FROM_HZ).filter(within).last();
    let minute: Vec<(f64, f64, Vec<u8>, f32)> = [
        distress(2.0, dsc::all_ships_hf(coast, 108, &frequency(8291e3)), 0.12),
        distress(14.0, dsc::test("538999904", coast, 117), 0.05),
        distress(24.0, dsc::test(coast, "538999904", 122), 0.12),
        distress(36.0, dsc::distress("538999903", 101, Some([14, 51, 0, 20, 30, 14, 5])), 0.04),
        others.map(|hz| (48.0, hz, dsc::proposed("002119999", "261999901", 100, 109, &[frequency(8779e3), frequency(8255e3)]), 0.07)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let from = (start_s / 60.0).floor() as i64;
    let stations: Vec<Station> = (from - 1..=((start_s + seconds) / 60.0) as i64)
        .flat_map(|m| minute.iter().map(move |(s, hz, info, power)| Station { hz: *hz, at_s: m as f64 * 60.0 + s, bits: transmission(info, true), power: *power }))
        .collect();
    let mut out = synth(&stations, start_s, seconds, fs, center_hz, path, start_s as u64);
    if within(&CHANNEL_HZ) {
        dsc::add_demo(&mut out, fs, CHANNEL_HZ - center_hz, start_s);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tones::BAUD;

    const FS: f64 = 48e3;
    const HZ: f64 = 8414.5e3;
    const MID: f64 = 8420e3;
    const FIX: Option<[u8; 7]> = Some([14, 51, 0, 20, 30, 14, 5]);

    fn station(hz: f64, at_s: f64, info: &[u8]) -> Station {
        Station { hz, at_s, bits: transmission(info, true), power: 0.2 }
    }

    /// Everything that a stream of `seconds` gives, a quarter of a second at a time.
    fn heard(stations: &[Station], seconds: f64, path: Path, seed: u64) -> Vec<Call> {
        let iq = synth(stations, 0.0, seconds, FS, MID, path, seed);
        let mut l = Listener::new(FS, MID);
        iq.chunks(12_000).for_each(|c| {
            l.push(c);
        });
        l.summary.calls
    }

    /// The noise for a strength of the bits against it, Eb/N0 in dB, of a station of 0.2.
    fn noise_at(eb_n0_db: f64) -> f32 {
        let n0 = 0.2f64 * 0.2 / BAUD / 10f64.powf(eb_n0_db / 10.0);
        (n0 * FS * 6.0).sqrt() as f32
    }

    #[test]
    fn a_distress_alert_and_its_answer() {
        let all = [station(HZ, 1.0, &dsc::distress("538999903", 101, FIX)), station(HZ, 12.5, &dsc::all_ships_hf("002619999", 108, &frequency(8291e3)))];
        let got = heard(&all, 24.0, Path { noise: 0.2, off_hz: 140.0, drift_ppm: 40.0, ..Path::default() }, 3);
        assert_eq!(got.len(), 2, "{got:?}");
        let (a, b) = (&got[0], &got[1]);
        assert_eq!((a.format, a.from.as_str(), a.nature, a.lat, a.lon, a.utc.as_deref(), a.hz), (112, "538999903", Some(101), Some(45.0 + 10.0 / 60.0), Some(-20.5), Some("14:05"), HZ));
        // the known characters begin after the dots
        assert!((a.at_s - 3.0).abs() < 0.03, "{}", a.at_s);
        assert_eq!((b.format, b.category, b.from.as_str(), b.telecommand, &b.working_hz[..], b.channel), (116, Some(108), "002619999", Some(109), &[8291e3][..], None));
    }

    #[test]
    fn what_calls_on_short_waves_propose_and_ask() {
        // two frequencies, one of them in tens of hertz, where a ship is, and where one that was asked is
        let mut fine = dsc::proposed("002619999", "261999901", 100, 113, &[[41, 25, 87], [50, 0, 0]]);
        fine.splice(fine.len() - 4.., [50, 40, 84, 21, 50, 117]);
        let mut place = dsc::test("261999901", "002619999", 117);
        place[12] = 109;
        place.splice(14..20, [55, 14, 51, 0, 20, 30]);
        let mut asked = dsc::test("261999901", "002619999", 122);
        asked[12] = 121;
        asked.splice(14.., [14, 51, 0, 20, 30, 126, 14, 5, 122]);
        let two = dsc::proposed("002119999", "261999901", 100, 109, &[frequency(8779e3), frequency(8255e3)]);
        let all: Vec<Station> = [two, fine, place, asked].iter().enumerate().map(|(k, info)| station(8436.5e3, 0.5 + 10.0 * k as f64, info)).collect();
        let got = heard(&all, 41.0, Path { noise: 0.2, ..Path::default() }, 9);
        assert_eq!(got.len(), 4, "{got:?}");
        assert_eq!(got[0].working_hz, [8779e3, 8255e3]);
        assert_eq!(got[1].working_hz, [12_587.5e3, 8421.5e3]);
        let there = (Some(45.0 + 10.0 / 60.0), Some(-20.5));
        assert_eq!(((got[2].lat, got[2].lon), got[2].working_hz.len()), (there, 0));
        assert_eq!(((got[3].lat, got[3].lon), got[3].utc.as_deref()), (there, Some("14:05")));
    }

    /// Ships of different strength on neighbouring channels at once, and one after another on the same.
    #[test]
    fn everybody_at_once() {
        let mut all: Vec<Station> = [8414.5e3, 8415e3, 8415.5e3, 8416e3, 8436.5e3, 8437e3, 8437.5e3]
            .iter()
            .enumerate()
            .map(|(k, &hz)| station(hz, 0.3 + 0.37 * k as f64, &dsc::test(&format!("26199990{k}"), "002619999", 117)))
            .collect();
        all[1].power = 0.05;
        all[4].power = 0.6;
        all.push(station(HZ, 9.0, &dsc::test("261999907", "002619999", 117)));
        let mut got: Vec<_> = heard(&all, 20.0, Path { noise: 0.2, off_hz: -60.0, ..Path::default() }, 4).into_iter().map(|c| (c.from, c.hz)).collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        let sent: Vec<_> = all.iter().enumerate().map(|(k, s)| (format!("26199990{k}"), s.hz)).collect();
        assert_eq!(got, sent);
    }

    #[test]
    fn channel_70_too() {
        let fs = 240e3;
        let hz = CHANNEL_HZ - 40e3;
        let mut iq = vec![Complex32::default(); (4.0 * fs) as usize];
        let calls = [(0.4, dsc::individual("261999901", "211999902", 100, 100, 72)), (0.95, dsc::all_ships("002619999", 108, 16)), (2.7, dsc::distress("538999903", 101, None))];
        for (at, info) in &calls {
            let packet = dsc::modulate(&dsc::transmission(info), fs, 41e3, 1.0, 0.3);
            iq[(at * fs) as usize..].iter_mut().zip(&packet).for_each(|(o, v)| *o += *v);
        }
        let mut g = crate::voice::Lcg(5);
        iq.iter_mut().for_each(|v| *v += Complex32::new(0.2 * g.next(), 0.2 * g.next()));
        let mut l = Listener::new(fs, hz);
        iq.chunks(60_000).for_each(|c| {
            l.push(c);
        });
        assert_eq!(l.summary.channels, [CHANNEL_HZ]);
        let got = &l.summary.calls;
        assert_eq!(got.iter().map(|c| c.from.as_str()).collect::<Vec<_>>(), ["261999901", "002619999", "538999903"], "{got:?}");
        assert!(got.iter().zip(&calls).all(|(c, (at, _))| c.hz == CHANNEL_HZ && (c.at_s - at).abs() < 0.03), "{got:?}");
    }

    /// Noise, a carrier, NAVTEX, random bits and dots that go on: nothing of it is a call.
    #[test]
    fn nothing_from_anything_else() {
        let mut g = crate::voice::Lcg(77);
        let random: Vec<u8> = (0..12_000).map(|_| g.bit()).collect();
        let navtex: Vec<u8> = crate::navtex::transmission(&[("FA12", "LIGHT BUOY UNLIT")], 30).into_iter().cycle().take(12_000).collect();
        let dots = (0..12_000).map(|i| (i % 2) as u8).collect();
        for (what, bits) in [("noise", vec![]), ("carrier", vec![1; 12_000]), ("dots", dots), ("random", random), ("navtex", navtex)] {
            let s = [Station { hz: HZ, at_s: 0.0, bits, power: 0.2 }];
            let got = heard(&s, 120.0, Path { noise: 0.3, ..Path::default() }, 1);
            assert!(got.is_empty(), "{what}: {got:?}");
        }
    }

    #[test]
    fn the_demo_is_read() {
        let heard = |fs: f64, hz: f64| {
            let mut l = Listener::new(fs, hz);
            (0..70).for_each(|s| {
                l.push(&demo(s as f64, 1.0, fs, hz));
            });
            l.summary.calls
        };
        let on = |hz: f64, other: f64, calls: &[Call]| {
            let got: Vec<_> = calls.iter().map(|c| (c.from.as_str(), c.format, c.hz)).collect();
            let first = ("002619999", 116, hz);
            assert_eq!(got, [first, ("538999904", 120, hz), ("002619999", 120, hz), ("538999903", 112, hz), ("002119999", 120, other), first], "{calls:?}");
        };
        on(HZ, 8436.5e3, &heard(96e3, 8426e3));
        on(2187.5e3, 2189.5e3, &heard(48e3, 2182e3));
        let vhf = heard(240e3, CHANNEL_HZ + 50e3);
        assert_eq!(vhf.iter().map(|c| c.from.as_str()).collect::<Vec<_>>(), ["261999901", "002619999", "261999901", "261999901", "261999901"], "{vhf:?}");
    }

    #[test]
    #[ignore]
    fn how_it_does() {
        for (name, fades_s, crackles) in [("steady", 0.0, 0.0), ("fades", 5.0, 0.0), ("crackles", 0.0, 3.0)] {
            for db in [4.0, 5.0, 6.0, 7.0, 8.0, 10.0, 12.0, 15.0, 20.0] {
                let one = |seed: u64| {
                    let all: Vec<Station> = (0..5).map(|k| station(HZ, 0.5 + 11.03 * k as f64 + 0.13 * seed as f64, &dsc::distress(&format!("5389999{seed}{k}"), 101, FIX))).collect();
                    let path = Path { noise: noise_at(db), off_hz: 95.0 - 21.0 * seed as f64, drift_ppm: 40.0, fades_s, crackles };
                    let calls = heard(&all, 56.0, path, 100 + seed);
                    let right = calls.iter().filter(|c| c.from.starts_with(&format!("5389999{seed}")) && c.nature == Some(101) && c.lon == Some(-20.5)).count();
                    (right, calls.len() - right)
                };
                let counted: Vec<(usize, usize)> = std::thread::scope(|s| {
                    let all: Vec<_> = (0..8).map(|seed| s.spawn(move || one(seed))).collect();
                    all.into_iter().map(|t| t.join().unwrap()).collect()
                });
                let (right, wrong) = counted.iter().fold((0, 0), |a, c| (a.0 + c.0, a.1 + c.1));
                println!("{name} {db} dB: {:.0} % read, {wrong} wrong", 100.0 * right as f64 / 40.0);
            }
        }
    }

    /// How often the beginning of a call is seen in an hour of noise, and how long a second of a wide stream takes.
    #[test]
    #[ignore]
    fn how_often_noise_begins_like_a_call() {
        let mut l = Listener::new(FS, MID);
        let mut begun = 0;
        for s in 0..720 {
            l.push(&synth(&[], 0.0, 5.0, FS, MID, Path { noise: 0.3, ..Path::default() }, s));
            begun += l.groups.iter().flat_map(|g| &g.channels).map(|c| c.begun.len()).sum::<usize>();
        }
        println!("{} channels, {begun} beginnings waiting, {} calls", l.summary.channels.len(), l.summary.calls.len());
        for (fs, hz) in [(240e3, 8420e3), (2.4e6, 12.6e6), (2.4e6, 156.6e6)] {
            let iq = synth(&[], 0.0, 4.0, fs, hz, Path { noise: 0.3, ..Path::default() }, 1);
            let mut l = Listener::new(fs, hz);
            let t = std::time::Instant::now();
            iq.chunks((fs / 4.0) as usize).for_each(|c| {
                l.push(c);
            });
            println!("{} channels at {fs}: {} ms for each second", l.summary.channels.len(), t.elapsed().as_millis() / 4);
        }
    }
}
