//! DVB-T confirmed and described by its TPS (ETSI EN 300 744 V1.6.1, clause 4.6): 17 (2K), 34 (4K) or 68 (8K)
//! carriers that all send the same bit every symbol by differential BPSK, 68 bits a frame: a sync word (inverted in
//! every other frame), the frame number in the superframe, constellation, hierarchy, code rates, guard interval,
//! mode and a byte of the cell ID, protected by a BCH (67,53) code shortened from (127,113). The carriers are found
//! as `ofdm` finds them, so a whole number of carrier spacings of frequency error does not matter; a frame counts
//! when its sync word and BCH check agree.
//!
//! Works at the elementary rate of the channel, 8/7 of its width: 64/7 MS/s for 8 MHz, 8 MS/s for 7, 48/7 for 6.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::ofdm::{binary_carriers, demodulate, find_word, groups, remainder, timing};

/// Generator of the BCH code without its x^14: x^9 + x^8 + x^6 + x^5 + x^4 + x^2 + x + 1.
pub(crate) const BCH_LOW: u128 = 0x377;
/// s1…s16 of frames 1 and 3; frames 2 and 4 send it inverted.
pub(crate) const SYNC: [u8; 16] = [0, 0, 1, 1, 0, 1, 0, 1, 1, 1, 1, 0, 1, 1, 1, 0];
const RATES: [&str; 5] = ["1/2", "2/3", "3/4", "5/6", "7/8"];
const GUARDS: [&str; 4] = ["1/32", "1/16", "1/8", "1/4"];
/// Symbols whose data cells go into the constellation: 12 096 cells in 2K, 48 384 in 8K.
const CELL_SYMBOLS: usize = 8;

/// TPS and continual pilot carriers of 2K (EN 300 744 tables 6 and 7); 4K and 8K repeat them every 1704.
pub(crate) const TPS_2K: [usize; 17] = [34, 50, 209, 346, 413, 569, 595, 688, 790, 901, 1073, 1219, 1262, 1286, 1469, 1594, 1687];
pub(crate) const CP_2K: [usize; 45] = [
    0, 48, 54, 87, 141, 156, 192, 201, 255, 279, 282, 333, 432, 450, 483, 525, 531, 618, 636, 714, 759, 765, 780, 804,
    873, 888, 918, 939, 942, 969, 984, 1050, 1101, 1107, 1110, 1137, 1140, 1146, 1206, 1269, 1323, 1377, 1491, 1683,
    1704,
];

/// The reference PRBS w_k (x^11 + x^2 + 1, all ones at the start), w_0 on carrier 0.
pub(crate) fn prbs(len: usize) -> Vec<u8> {
    let mut reg = [1u8; 11];
    (0..len)
        .map(|_| {
            let out = reg[10];
            let fb = reg[10] ^ reg[8];
            reg.rotate_right(1);
            reg[0] = fb;
            out
        })
        .collect()
}

/// What the TPS of a multiplex says.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Report {
    /// "2K", "4K" or "8K".
    pub mode: String,
    pub guard: String,
    /// "QPSK", "16-QAM" or "64-QAM".
    pub constellation: String,
    /// Hierarchical modulation's α (1, 2 or 4), none when not hierarchical.
    pub alpha: Option<u8>,
    pub code_rate: String,
    /// Of the low-priority stream, when hierarchical.
    pub code_rate_lp: Option<String>,
    pub cell_id: Option<u16>,
    /// Useful bit rate of the transport stream(s), Mbit/s.
    pub bitrate_mbps: Option<f32>,
    /// TPS frames whose sync word and BCH check agreed; 0 where the radio's own demodulator read them (`demodulated`).
    pub frames: u32,
    pub bandwidth_mhz: f32,
    pub seconds: f32,
    /// The data down to the transport stream; none when it was not tried or did not decode.
    pub data: Option<crate::dvbt_data::Data>,
    /// The equalised data cells against the constellation the TPS names: the card has it from `wasm.rs`.
    #[serde(skip)]
    pub cells: Option<Constellation>,
}

/// The points of the TPS's constellation (0 QPSK, 1 16-QAM, 2 64-QAM), with a mean power of one. Hierarchical
/// modulation moves the points of each quadrant out by α − 1 on both axes (EN 300 744 figures 9a to 9c).
fn ideal(constellation: u32, alpha: u8) -> Option<(&'static str, Vec<Complex32>)> {
    if constellation == 0 {
        return Some(("qpsk", constellation::phases(4, std::f32::consts::FRAC_PI_4)));
    }
    let (name, side) = [("qam16", 4i32), ("qam64", 8)].get(constellation as usize - 1).copied()?;
    let at = |i: i32| {
        let v = (2 * i - side + 1) as f32;
        v + v.signum() * (alpha as f32 - 1.0)
    };
    let pts: Vec<Complex32> = (0..side).flat_map(|q| (0..side).map(move |i| Complex32::new(at(i), at(q)))).collect();
    let p = pts.iter().map(|v| v.norm_sqr()).sum::<f32>() / pts.len() as f32;
    Some((name, pts.iter().map(|v| v / p.sqrt()).collect()))
}

/// The 68 bits of a TPS frame (s0 first) from its fields; `cell_byte` is the byte of the cell ID it carries.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tps_bits(frame: u8, constellation: u8, hierarchy: u8, cr_hp: u8, cr_lp: u8, guard: u8, mode: u8, cell_byte: Option<u8>) -> Vec<u8> {
    let mut s = vec![0u8];
    let inv = frame % 2 == 1;
    s.extend(SYNC.iter().map(|&b| b ^ inv as u8));
    let put = |s: &mut Vec<u8>, v: u32, n: usize| s.extend((0..n).rev().map(|i| (v >> i & 1) as u8));
    put(&mut s, if cell_byte.is_some() { 31 } else { 23 }, 6);
    put(&mut s, frame as u32, 2);
    put(&mut s, constellation as u32, 2);
    put(&mut s, hierarchy as u32, 3);
    put(&mut s, cr_hp as u32, 3);
    put(&mut s, cr_lp as u32, 3);
    put(&mut s, guard as u32, 2);
    put(&mut s, mode as u32, 2);
    put(&mut s, cell_byte.unwrap_or(0) as u32, 8);
    put(&mut s, 0, 6);
    let p = crate::ofdm::parity(&s[1..54], BCH_LOW, 14);
    s.extend(p);
    s
}

/// A good TPS frame: s1…s67.
struct Frame {
    bits: Vec<u8>,
}

impl Frame {
    fn field(&self, from: usize, n: usize) -> u32 {
        // s_k is bits[k - 1]
        self.bits[from - 1..from - 1 + n].iter().fold(0, |v, &b| v << 1 | b as u32)
    }
}

/// Frames in a stream of differential bits (1: the phase turned over), either sign.
fn frames(bits: &[u8]) -> Vec<Frame> {
    let mut out = Vec::new();
    for flip in [0u8, 1] {
        let b: Vec<u8> = bits.iter().map(|v| v ^ flip).collect();
        for (i, _) in find_word(&b, &SYNC, 1) {
            if i + 67 > b.len() {
                continue;
            }
            let word = &b[i..i + 67];
            if remainder(word, BCH_LOW, 14) == 0 {
                out.push(Frame { bits: word.to_vec() });
            }
        }
    }
    out
}

/// Useful bit rate: data carriers × bits × code rate × 188/204 over the symbol's length.
fn bitrate(n: usize, bits: u32, rate: f64, alpha_lp: Option<f64>, tu_s: f64, guard: f64) -> f64 {
    let data = match n {
        2048 => 1512.0,
        4096 => 3024.0,
        _ => 6048.0,
    };
    let ts = tu_s * (1.0 + guard);
    let one = |b: f64, r: f64| data * b * r * 188.0 / 204.0 / ts / 1e6;
    match alpha_lp {
        // hierarchical: 2 bits to the high-priority stream, the rest to the low
        Some(r_lp) => one(2.0, rate) + one(bits as f64 - 2.0, r_lp),
        None => one(bits as f64, rate),
    }
}

/// TPS of the DVB-T multiplex at the centre of a capture at the channel's elementary rate `fs`. `tu_us`, when the
/// features measured the symbol, narrows the modes tried.
pub fn report(iq: &[Complex32], fs: f64, tu_us: Option<f32>) -> Option<Report> {
    report_with_data(iq, fs, tu_us, 0)
}

/// [`report`], and the data down to the transport stream, about `max_bits` decoded bits at most.
pub fn report_with_data(iq: &[Complex32], fs: f64, tu_us: Option<f32>, max_bits: usize) -> Option<Report> {
    let (mut r, sent, sym) = look(iq, fs, tu_us)?;
    r.data = sent.filter(|_| max_bits > 0).and_then(|p| crate::dvbt_data::read(&sym, p.mode, p.constellation, p.rate, max_bits));
    Some(r)
}

/// What it takes to decode the data of a multiplex that is not hierarchical, by the numbers in the TPS, and the length
/// of its symbols without the guard and that of the guard, in samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sent {
    pub mode: u8,
    pub constellation: u8,
    pub rate: u8,
    pub n: usize,
    pub g: usize,
}

/// The report without the data, what the data is sent as, and the demodulated symbols.
#[allow(clippy::type_complexity)]
pub(crate) fn look(iq: &[Complex32], fs: f64, tu_us: Option<f32>) -> Option<(Report, Option<Sent>, Vec<Vec<Complex32>>)> {
    let bandwidth_mhz = [6.0, 7.0, 8.0f64].into_iter().find(|w| (fs - w * 8e6 / 7.0).abs() < 10.0)? as f32;
    let sizes: Vec<usize> = [2048usize, 4096, 8192]
        .into_iter()
        .filter(|&n| tu_us.is_none_or(|t| ((n as f64 / fs * 1e6) / t as f64 - 1.0).abs() < 0.03))
        .collect();
    if sizes.is_empty() {
        return None;
    }
    let t = timing(iq, &sizes, &[4, 8, 16, 32], (0.2 * fs) as usize)?;
    if t.quality < 0.2 {
        return None;
    }
    let sym = demodulate(iq, &t);
    let cs = binary_carriers(&sym);
    // the TPS carriers (17 in 2K, 68 in 8K) all send the same bits: the first group whose bits hold good frames
    let good = groups(&cs).into_iter().filter(|g| g.0 >= 4).find_map(|(_, z)| {
        let bits: Vec<u8> = z.iter().map(|&v| (v < 0.0) as u8).collect();
        let f = frames(&bits);
        (!f.is_empty()).then_some(f)
    })?;
    let first = &good[0];
    let constellation = first.field(25, 2);
    let hierarchy = first.field(27, 3);
    let (cr_hp, cr_lp) = (first.field(30, 3), first.field(33, 3));
    let guard = first.field(36, 2) as usize;
    let mode = first.field(38, 2);
    let n = match mode {
        0 => 2048,
        1 => 8192,
        2 => 4096,
        _ => return None,
    };
    let alpha = match hierarchy & 3 {
        0 => None,
        a => Some([1u8, 2, 4][a as usize - 1]),
    };
    // the cell ID's high byte comes in frames 1 and 3, the low in 2 and 4
    let byte = |odd: bool| good.iter().find(|f| f.field(17, 6) >= 31 && (f.field(23, 2) % 2 == 1) == odd).map(|f| f.field(40, 8) as u16);
    let cell_id = match (byte(false), byte(true)) {
        (Some(hi), Some(lo)) => Some(hi << 8 | lo),
        _ => None,
    };
    let tps = Tps { constellation: constellation as u8, hierarchy: hierarchy as u8, rate_hp: cr_hp as u8, rate_lp: cr_lp as u8, guard: guard as u8, mode: mode as u8 };
    let told = tps.report(bandwidth_mhz)?;
    let sent = (alpha.is_none() && sym[0].len() == n)
        .then_some(Sent { mode: mode as u8, constellation: constellation as u8, rate: cr_hp as u8, n: t.n, g: t.g });
    let cells = ideal(constellation, alpha.unwrap_or(1))
        .and_then(|(name, pts)| {
            let carriers = [1705u32, 6817, 3409][mode as usize];
            constellation::measure_carriers(name, &crate::dvbt_data::cells(&sym, mode as u8, CELL_SYMBOLS), carriers, fs / n as f64, &pts)
        });
    let report = Report { cell_id, frames: good.len() as u32, seconds: (iq.len() as f64 / fs) as f32, cells, ..told };
    Some((report, sent, sym))
}

/// What the TPS say, by the numbers of the standard's tables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tps {
    pub constellation: u8,
    pub hierarchy: u8,
    pub rate_hp: u8,
    pub rate_lp: u8,
    pub guard: u8,
    pub mode: u8,
}

impl Tps {
    /// In that order.
    pub fn from_bytes(b: &[u8]) -> Option<Tps> {
        let &[constellation, hierarchy, rate_hp, rate_lp, guard, mode] = b else { return None };
        Some(Tps { constellation, hierarchy, rate_hp, rate_lp, guard, mode })
    }

    /// In words; none for numbers that the tables keep for later.
    fn report(&self, bandwidth_mhz: f32) -> Option<Report> {
        let n = *[2048usize, 8192, 4096].get(self.mode as usize)?;
        let alpha = match self.hierarchy & 3 {
            0 => None,
            a => Some([1u8, 2, 4][a as usize - 1]),
        };
        let rate = |c: u8| RATES.get(c as usize).map(|s| s.to_string());
        let frac = |s: &str| {
            let (a, b) = s.split_once('/').unwrap();
            a.parse::<f64>().unwrap() / b.parse::<f64>().unwrap()
        };
        let code_rate = rate(self.rate_hp)?;
        let code_rate_lp = if alpha.is_some() { rate(self.rate_lp) } else { None };
        let (constellation, bits) = *[("QPSK", 2u32), ("16-QAM", 4), ("64-QAM", 6)].get(self.constellation as usize)?;
        let guard = *GUARDS.get(self.guard as usize)?;
        let tu = n as f64 / (bandwidth_mhz as f64 * 8e6 / 7.0);
        Some(Report {
            mode: ["2K", "8K", "4K"][self.mode as usize].into(),
            guard: guard.into(),
            constellation: constellation.into(),
            alpha,
            bitrate_mbps: Some(bitrate(n, bits, frac(&code_rate), code_rate_lp.as_deref().map(frac), tu, frac(guard)) as f32),
            code_rate,
            code_rate_lp,
            cell_id: None,
            frames: 0,
            bandwidth_mhz,
            seconds: 0.0,
            data: None,
            cells: None,
        })
    }
}

/// The report of a multiplex that the radio's own demodulator received (the RTL2832U's): the TPS it read, and
/// `seconds` of the transport stream it gave, cut anywhere. No TPS frames are counted: the demodulator doesn't say.
pub fn demodulated(tps: &Tps, bandwidth_mhz: f32, stream: &[u8], seconds: f32) -> Option<Report> {
    let mut packets = crate::mpeg_ts::Packets::default();
    packets.push(stream);
    let data = (packets.good > 0).then(|| crate::dvbt_data::Data { symbols: 0, packets: packets.good, bad_packets: packets.bad, ts: packets.demux.summary() });
    Some(Report { seconds, data, ..tps.report(bandwidth_mhz)? })
}

/// A DVB-T signal at the elementary rate of a `bw_mhz` channel: TPS, continual and scattered pilots where the
/// standard puts them (boosted, signs from its PRBS), superframe from frame 0. The data cells carry the demo's
/// made-up transport stream; random QAM in hierarchical modes (on the points α moves) and 4K.
pub mod synth {
    use super::*;
    use rustfft::FftPlanner;

    #[derive(Clone, Copy)]
    pub struct Params {
        /// 0: 2K, 1: 8K, 2: 4K.
        pub mode: u8,
        /// 0: QPSK, 1: 16-QAM, 2: 64-QAM.
        pub constellation: u8,
        pub hierarchy: u8,
        pub cr_hp: u8,
        pub cr_lp: u8,
        /// 0: 1/32 … 3: 1/4.
        pub guard: u8,
        pub cell_id: Option<u16>,
    }

    pub fn signal(p: &Params, bw_mhz: f64, seconds: f64, seed: u64) -> Vec<Complex32> {
        let total = (seconds * bw_mhz * 8e6 / 7.0) as usize;
        let mut tx = Transmitter::new(p, crate::mpeg_ts::synth::Mux::example_dvbt(), seed);
        let mut out = Vec::with_capacity(total);
        while out.len() < total {
            out.extend(tx.symbol());
        }
        out.truncate(total);
        out
    }

    /// The same signal symbol by symbol, for as long as one likes, `mux` in its data cells.
    pub struct Transmitter {
        p: Params,
        source: Option<crate::dvbt_data::Source>,
        /// The PRBS of the pilots; of each carrier whether it is a continual pilot (2) or has TPS (1).
        w: Vec<u8>,
        kind: Vec<u8>,
        ifft: std::sync::Arc<dyn rustfft::Fft<f32>>,
        tps_state: Vec<f32>,
        frame_bits: Vec<u8>,
        /// Symbols sent.
        idx: usize,
        rng: crate::ofdm::synth::Rng,
    }

    impl Transmitter {
        pub fn new(p: &Params, mux: crate::mpeg_ts::synth::Mux, seed: u64) -> Transmitter {
            let n = [2048usize, 8192, 4096][p.mode as usize];
            let kmax = [1704usize, 6816, 3408][p.mode as usize];
            let mut kind = vec![0u8; kmax + 1];
            let reps = kmax / 1704;
            for r in 0..reps {
                CP_2K.iter().for_each(|k| kind[k + 1704 * r] = 2);
                TPS_2K.iter().for_each(|k| kind[k + 1704 * r] = 1);
            }
            Transmitter {
                source: (p.hierarchy == 0).then(|| crate::dvbt_data::Source::new(mux, p.mode, p.constellation, p.cr_hp)).flatten(),
                w: prbs(kmax + 1),
                kind,
                ifft: FftPlanner::<f32>::new().plan_fft_inverse(n),
                tps_state: vec![1.0; kmax + 1],
                frame_bits: Vec::new(),
                idx: 0,
                rng: crate::ofdm::synth::Rng(seed),
                p: *p,
            }
        }

        /// The next symbol with its guard interval; the power of a sample is about that of a data cell times the carriers
        /// over the FFT's size.
        pub fn symbol(&mut self) -> Vec<Complex32> {
            let p = &self.p;
            let (n, kmax) = (self.ifft.len(), self.w.len() - 1);
            let g = n / [32usize, 16, 8, 4][p.guard as usize];
            let levels = 1usize << [1usize, 2, 3][p.constellation as usize];
            let alpha = [1.0f32, 1.0, 2.0, 4.0][(p.hierarchy & 3) as usize];
            // a level of one axis, the inner ones α from the axis
            let axis = |i: usize| {
                let v = (2 * i) as f32 - (levels as f32 - 1.0);
                v + v.signum() * (alpha - 1.0)
            };
            let norm = (2.0 * (0..levels).map(|i| axis(i) * axis(i)).sum::<f32>() / levels as f32).sqrt();
            let (frame, l) = (self.idx / 68, self.idx % 68);
            if l == 0 {
                let f = (frame % 4) as u8;
                let byte = p.cell_id.map(|c| if f % 2 == 0 { (c >> 8) as u8 } else { c as u8 });
                self.frame_bits = tps_bits(f, p.constellation, p.hierarchy, p.cr_hp, p.cr_lp, p.guard, p.mode, byte);
            }
            let cells = self.source.as_mut().map(|s| s.symbol(l));
            let mut next = cells.iter().flatten();
            let mut x = vec![Complex32::default(); n];
            for k in 0..=kmax {
                let ref_sign = 1.0 - 2.0 * self.w[k] as f32;
                let v = if self.kind[k] == 1 {
                    let s = if l == 0 { ref_sign } else { self.tps_state[k] * (1.0 - 2.0 * self.frame_bits[l] as f32) };
                    self.tps_state[k] = s;
                    Complex32::new(s, 0.0)
                } else if self.kind[k] == 2 || (k % 12 == 3 * (l % 4)) {
                    Complex32::new(4.0 / 3.0 * ref_sign, 0.0)
                } else if let Some(&c) = next.next() {
                    c
                } else {
                    let lv = |r: f64| axis(((r * levels as f64) as usize).min(levels - 1));
                    Complex32::new(lv(self.rng.next()), lv(self.rng.next())) / norm
                };
                let bin = (k as i64 - (kmax / 2) as i64).rem_euclid(n as i64) as usize;
                x[bin] = v;
            }
            self.ifft.process(&mut x);
            let scale = 1.0 / (n as f32).sqrt();
            self.idx += 1;
            x[n - g..].iter().chain(&x).map(|v| v * scale).collect()
        }
    }

    /// A multiplex on the air for as long as one likes, in an 8 MHz channel as a radio tuned to it gives it.
    pub struct Live {
        tx: Transmitter,
        mixer: crate::fm::Mixer,
        rng: crate::ofdm::synth::Rng,
        noise: f32,
        ready: Vec<u8>,
    }

    impl Live {
        /// The demo's multiplex, 8K with 16-QAM at 1/2 and a guard interval of 1/4, whose television services play `videos`
        /// (access units of H.264, then of MPEG-2, 25 a second) and `sounds` (Layer II frames) over and over.
        pub fn demo(videos: Vec<Vec<Vec<u8>>>, sounds: Vec<Vec<Vec<u8>>>, seed: u64) -> Live {
            let p = Params { mode: 1, constellation: 1, hierarchy: 0, cr_hp: 0, cr_lp: 0, guard: 3, cell_id: Some(0x0E21) };
            let mut mux = crate::mpeg_ts::synth::Mux::example_dvbt();
            let packets_per_s = super::bitrate(8192, 4, 0.5, None, 896e-6, 0.25) * 1e6 / (8.0 * crate::mpeg_ts::PACKET as f64);
            let pids: Vec<Vec<(u8, u16)>> = mux.services.iter().map(|s| s.streams.clone()).collect();
            for (streams, units) in pids.iter().filter(|s| s.len() > 1).zip(videos) {
                mux.feed(streams[0].1, units, 25.0, packets_per_s);
            }
            // the radio station plays the first one's again
            for (streams, frames) in pids.iter().zip(sounds.iter().cycle()) {
                mux.feed_sound(streams[streams.len() - 1].1, frames.clone(), 48_000.0 / 1152.0, packets_per_s);
            }
            crate::tv_text::synth::teletext(&mut mux, 0x0301, 0x113, packets_per_s);
            Live::new(&p, mux, 2_900.0, 0.05, seed)
        }

        /// `cfo_hz` off, with noise of `noise` RMS per component beside carriers of power 1.
        pub fn new(p: &Params, mux: crate::mpeg_ts::synth::Mux, cfo_hz: f64, noise: f32, seed: u64) -> Live {
            Live {
                tx: Transmitter::new(p, mux, seed),
                mixer: crate::fm::Mixer::new(-cfo_hz, 64e6 / 7.0),
                rng: crate::ofdm::synth::Rng(seed ^ 0x5eed),
                noise,
                ready: Vec::new(),
            }
        }

        /// The next samples, cs8 at 64/7 MS/s.
        pub fn next(&mut self, samples: usize) -> Vec<u8> {
            while self.ready.len() < 2 * samples {
                let mut x = self.tx.symbol();
                self.mixer.process(&mut x);
                for v in x {
                    let mut part = |v: f32| ((v + self.noise * self.rng.gauss()) * 23.0).round().clamp(-127.0, 127.0) as i8 as u8;
                    self.ready.extend([part(v.re), part(v.im)]);
                }
            }
            self.ready.drain(..2 * samples).collect()
        }
    }

    /// The signal through a receiver: `cfo_hz` off, its clock `ppm` fast, noise of `noise` RMS per component.
    pub fn received(x: &[Complex32], fs: f64, cfo_hz: f64, ppm: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        let mut y = if ppm != 0.0 { crate::ofdm::synth::drift(x, ppm) } else { x.to_vec() };
        crate::fm::Mixer::new(-cfo_hz, fs).process(&mut y);
        let mut rng = crate::ofdm::synth::Rng(seed ^ 0x5eed);
        for v in &mut y {
            *v += Complex32::new(noise * rng.gauss(), noise * rng.gauss());
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;

    #[test]
    fn the_bch_generator_divides_x127_plus_1() {
        let mut p = vec![0u8; 128];
        p[0] = 1;
        p[127] = 1;
        assert_eq!(remainder(&p, BCH_LOW, 14), 0);
    }

    #[test]
    fn tps_frames_check() {
        let b = tps_bits(2, 2, 0, 1, 0, 3, 1, Some(0x5C));
        assert_eq!(b.len(), 68);
        assert_eq!(remainder(&b[1..], BCH_LOW, 14), 0);
        assert_eq!(&b[1..17], &SYNC);
        let odd = tps_bits(1, 2, 0, 1, 0, 3, 1, Some(0x5C));
        assert!(odd[1..17].iter().zip(&SYNC).all(|(a, b)| a != b));
    }

    #[test]
    fn an_8k_multiplex_with_frequency_error_drift_and_noise() {
        let p = Params { mode: 1, constellation: 2, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 3, cell_id: Some(0x2A5C) };
        let fs = 64e6 / 7.0;
        let x = signal(&p, 8.0, 0.5, 1);
        // 3.4 carrier spacings off, 15 ppm fast, about 15 dB SNR
        let y = received(&x, fs, 3.4 * fs / 8192.0, 15.0, 0.18, 2);
        let r = report(&y, fs, None).expect("TPS");
        assert_eq!((r.mode.as_str(), r.guard.as_str(), r.constellation.as_str()), ("8K", "1/4", "64-QAM"));
        assert_eq!((r.code_rate.as_str(), r.alpha, r.cell_id), ("2/3", None, Some(0x2A5C)));
        assert!(r.frames >= 4, "{r:?}");
        let mbps = r.bitrate_mbps.unwrap();
        assert!((mbps - 19.91).abs() < 0.02, "{mbps}");
    }

    #[test]
    fn what_the_radio_s_own_demodulator_received() {
        let mut mux = crate::mpeg_ts::synth::Mux::example_dvbt();
        let mut stream: Vec<u8> = (0..20_000).flat_map(|_| mux.packet()).collect();
        // one packet that could not be put right, some bytes lost in the middle, and the stretch begins inside a packet
        stream[5_000 * 188 + 1] |= 0x80;
        stream.drain(9_000 * 188 + 40..9_000 * 188 + 140);
        let r = demodulated(&Tps::from_bytes(&[2, 0, 1, 0, 3, 1]).unwrap(), 8.0, &stream[77..], 1.5).expect("a report");
        // as the demodulator in `report` says the same TPS
        assert_eq!((r.mode.as_str(), r.guard.as_str(), r.constellation.as_str(), r.code_rate.as_str(), r.alpha), ("8K", "1/4", "64-QAM", "2/3", None));
        assert!((r.bitrate_mbps.unwrap() - 19.91).abs() < 0.02 && r.frames == 0 && r.seconds == 1.5);
        let d = r.data.expect("packets");
        assert!(d.packets >= 19_990 && d.bad_packets == 1, "{} {}", d.packets, d.bad_packets);
        assert!(d.ts.services.iter().all(|s| s.name.is_some()) && d.ts.services.len() == 3, "{:?}", d.ts);
        // hierarchical, 7 MHz, and nothing but noise in the stream
        let noise: Vec<u8> = (0..400_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let r = demodulated(&Tps::from_bytes(&[1, 2, 0, 2, 0, 0]).unwrap(), 7.0, &noise, 1.0).expect("a report");
        assert_eq!((r.mode.as_str(), r.alpha, r.code_rate_lp.as_deref(), r.data.is_none()), ("2K", Some(2), Some("3/4"), true));
        // numbers the tables keep for later
        assert!(demodulated(&Tps::from_bytes(&[3, 0, 1, 0, 3, 1]).unwrap(), 8.0, &noise, 1.0).is_none());
        assert!(demodulated(&Tps::from_bytes(&[2, 0, 5, 0, 3, 1]).unwrap(), 8.0, &noise, 1.0).is_none());
    }

    #[test]
    fn a_hierarchical_2k_multiplex_in_7_mhz() {
        let p = Params { mode: 0, constellation: 1, hierarchy: 2, cr_hp: 0, cr_lp: 2, guard: 0, cell_id: None };
        let fs = 8e6;
        let x = signal(&p, 7.0, 0.3, 3);
        let y = received(&x, fs, -1.7 * fs / 2048.0 + 230.0, -12.0, 0.15, 4);
        let r = report(&y, fs, Some(256.0)).expect("TPS");
        assert_eq!((r.mode.as_str(), r.guard.as_str(), r.constellation.as_str()), ("2K", "1/32", "16-QAM"));
        assert_eq!((r.alpha, r.code_rate.as_str(), r.code_rate_lp.as_deref(), r.cell_id), (Some(2), "1/2", Some("3/4"), None));
    }

    /// MER of a capture with noise of `sigma` per component, against what that noise alone gives: 1/(2σ²) on each
    /// carrier, a little less for the error of a channel taken from pilots.
    fn mer(p: &Params, bw: f64, fs: f64, sigma: f32) -> (String, f32) {
        let x = signal(p, bw, 0.12, 5);
        let y = received(&x, fs, 2.3 * fs / 2048.0 + 410.0, 8.0, sigma, 6);
        let c = report_with_data(&y, fs, None, 0).expect("TPS").cells.expect("cells");
        (c.modulation.to_string(), c.mer_db)
    }

    #[test]
    fn a_tone_in_the_channel_shows_on_its_carriers() {
        let p = Params { mode: 0, constellation: 2, hierarchy: 0, cr_hp: 2, cr_lp: 0, guard: 2, cell_id: None };
        let fs = 64e6 / 7.0;
        let x = signal(&p, 8.0, 0.12, 5);
        let mut y = received(&x, fs, 2.3 * fs / 2048.0 + 410.0, 8.0, 0.03, 6);
        // 2 MHz above the middle, with the 2.4 carriers of offset taken off: carrier 852 + 450
        for (i, v) in y.iter_mut().enumerate() {
            *v += Complex32::from_polar(0.02, (std::f64::consts::TAU * 2e6 * i as f64 / fs) as f32);
        }
        let c = report_with_data(&y, fs, None, 0).expect("TPS").cells.expect("cells");
        let m = c.carriers.as_ref().expect("carriers");
        assert_eq!((m.per_group, m.mer_db.len()), (18, 95));
        assert!((m.spacing_hz - 4464.3).abs() < 1.0, "{}", m.spacing_hz);
        let worst = (0..95).min_by(|&a, &b| m.mer_db[a].unwrap_or(99.0).total_cmp(&m.mer_db[b].unwrap_or(99.0))).unwrap();
        assert!((71..=73).contains(&worst), "{worst}: {:?}", m.mer_db);
        let others = m.mer_db.iter().enumerate().filter(|(i, _)| i.abs_diff(worst) > 1).filter_map(|(_, v)| *v);
        assert!(others.clone().all(|v| v > m.mer_db[worst].unwrap() + 6.0), "{:?}", m.mer_db);
    }

    #[test]
    fn the_data_cells_measure_the_noise_on_them() {
        let p = Params { mode: 0, constellation: 2, hierarchy: 0, cr_hp: 2, cr_lp: 0, guard: 2, cell_id: None };
        let fs = 64e6 / 7.0;
        // with more noise, decisions on the wrong point would make the error look smaller than it is
        for sigma in [0.03f32, 0.05] {
            let (m, db) = mer(&p, 8.0, fs, sigma);
            let expected = 10.0 * (1.0 / (2.0 * sigma * sigma)).log10();
            assert_eq!(m, "qam64");
            assert!(db < expected + 0.5 && db > expected - 1.5, "σ {sigma}: {db} dB, {expected} expected");
        }
        let (_, clean) = mer(&p, 8.0, fs, 0.0);
        assert!(clean > 35.0, "{clean}");
    }

    #[test]
    fn hierarchical_cells_on_their_own_points() {
        let p = Params { mode: 0, constellation: 1, hierarchy: 2, cr_hp: 0, cr_lp: 2, guard: 0, cell_id: None };
        let (m, db) = mer(&p, 7.0, 8e6, 0.04);
        let expected = 10.0 * (1.0 / (2.0f32 * 0.04 * 0.04)).log10();
        assert_eq!(m, "qam16");
        assert!(db > expected - 1.5, "{db} dB, {expected} expected");
    }

    #[test]
    fn noise_and_other_ofdm_give_nothing() {
        let fs = 64e6 / 7.0;
        let mut rng = crate::ofdm::synth::Rng(9);
        let noise: Vec<Complex32> = (0..(0.3 * fs) as usize).map(|_| Complex32::new(rng.gauss(), rng.gauss())).collect();
        assert!(report(&noise, fs, None).is_none());
    }
}
