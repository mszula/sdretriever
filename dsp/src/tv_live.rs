//! Digital television live, for the systems whose stream has no frames that stand on their own (DVB-T2 has, see
//! `dvbt2_data`): DVB-T, ATSC and DTMB, and of the satellites DVB-S and DVB-S2. A channel's samples are cut into stretches that overlap by as much as the time
//! interleaver spreads a packet over and what a decoder needs to find its feet. Each stretch is decoded on its own, in
//! whichever worker is free, to packets that know where in the stream they began. `Joined` puts them back in a row,
//! without those that came twice.

use std::collections::VecDeque;

use rustfft::num_complex::Complex32;

use crate::dvbt::Sent;
use crate::dvbt2_data::cs8_iq;
use crate::mpeg_ts::{Demux, PACKET};
use crate::{atsc, atsc_data, dtmb_data, dvbs, dvbt, dvbt_data, ofdm};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum System {
    Dvbt,
    Atsc,
    Dtmb,
    /// DVB-S or DVB-S2, which the receiver tells apart itself, at a symbol rate.
    Dvbs(f64),
}

impl System {
    /// "dvbt", "atsc", "dtmb", or "dvbs:" and the symbol rate.
    pub fn parse(s: &str) -> Option<System> {
        if let Some(rate) = s.strip_prefix("dvbs:") {
            return rate.parse().ok().filter(|r| *r > 0.0).map(System::Dvbs);
        }
        Some(match s {
            "dvbt" => System::Dvbt,
            "atsc" => System::Atsc,
            "dtmb" => System::Dtmb,
            _ => return None,
        })
    }

    /// Seconds from one stretch to the next, and by how many a stretch goes on into the next one.
    fn seconds(self) -> (f64, f64) {
        match self {
            // twelve packets of the interleaver, and a group of eight for the energy dispersal
            System::Dvbt => (0.4, 0.035),
            // a field, as a stretch is decoded from its first field sync on, and 52 segments of the interleaver
            System::Atsc => (0.4, 0.04),
            // the deeper interleaver: 510 frames of the longest kind
            System::Dtmb => (0.6, 0.335),
            // two of the longest frames of DVB-S2, as a stretch is decoded from the first whole one on; the interleaver
            // of DVB-S is shorter
            System::Dvbs(rate) => ((140e3 / rate).max(0.1), 70e3 / rate),
        }
    }
}

/// What a stretch of a channel gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stretch {
    /// How far the symbols lay from where they belong, dB.
    pub mer_db: f32,
    /// Each packet with the sample of the stretch it begins at, None for one that the codes could not put right.
    pub packets: Vec<(f64, Option<[u8; PACKET]>)>,
}

impl Stretch {
    /// As bytes, to go from a worker to whoever joins the stretches.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(8 + self.packets.len() * (9 + PACKET));
        b.extend(self.mer_db.to_le_bytes());
        for (at, p) in &self.packets {
            b.extend(at.to_le_bytes());
            b.push(p.is_some() as u8);
            b.extend(p.iter().flatten());
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Option<Stretch> {
        let mer_db = f32::from_le_bytes(b.get(..4)?.try_into().ok()?);
        let (mut at, mut packets) = (4, Vec::new());
        while at < b.len() {
            let start = f64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?);
            let good = *b.get(at + 8)? == 1;
            at += 9;
            packets.push((start, if good { Some(b.get(at..at + PACKET)?.try_into().ok()?) } else { None }));
            at += if good { PACKET } else { 0 };
        }
        Some(Stretch { mer_db, packets })
    }
}

/// Cuts a channel's samples at `fs` (cs8, centred on it) into stretches.
pub struct Slicer {
    step: usize,
    over: usize,
    buf: Vec<u8>,
    at: u64,
}

impl Slicer {
    pub fn new(system: System, fs: f64) -> Slicer {
        let (step, over) = system.seconds();
        Slicer { step: (step * fs) as usize, over: (over * fs) as usize, buf: Vec::new(), at: 0 }
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.buf.extend_from_slice(cs8);
    }

    /// The next stretch, once all of it is in, and where it starts in the stream (samples).
    pub fn take(&mut self) -> Option<(Vec<u8>, u64)> {
        let cut = self.buf.get(..2 * (self.step + self.over))?.to_vec();
        self.buf.drain(..2 * self.step);
        let at = self.at;
        self.at += self.step as u64;
        Some((cut, at))
    }

    /// Samples from one stretch to the next.
    pub fn step(&self) -> usize {
        self.step
    }
}

/// Decodes stretches one at a time. What it finds out about the channel makes the next one quicker.
pub struct StretchDecoder {
    system: System,
    fs: f64,
    sent: Option<Sent>,
    dtmb: dtmb_data::Receiver,
    dvbs: dvbs::Receiver,
}

impl StretchDecoder {
    pub fn new(system: System, fs: f64) -> StretchDecoder {
        StretchDecoder { system, fs, sent: None, dtmb: Default::default(), dvbs: Default::default() }
    }

    pub fn decode(&mut self, cs8: &[u8]) -> Option<Stretch> {
        let x = cs8_iq(cs8);
        // packets that begin past the next stretch's start are its own; a few more help to join them
        let (step, over) = self.system.seconds();
        let limit = (step + 0.004) * self.fs + if self.system == System::Atsc { 0.0245 * self.fs } else { 0.0 };
        match self.system {
            System::Dvbt => self.dvbt(&x, limit),
            System::Atsc => self.atsc(&x),
            System::Dtmb => self.dtmb.stretch(&x, limit),
            System::Dvbs(rate) => {
                let iq = dvbs::Iq { len: x.len(), fs: self.fs, read: &|at, out| out.copy_from_slice(&x[at..at + out.len()]) };
                let (mer_db, packets) = self.dvbs.stretch(&iq, 1.2 * rate, (step + 0.3 * over) * self.fs)?;
                Some(Stretch { mer_db, packets })
            }
        }
    }

    fn atsc(&mut self, x: &[Complex32]) -> Option<Stretch> {
        let (pilot_hz, sync) = atsc::found(x, self.fs)?;
        let mut packets = Vec::new();
        let (_, mer_db) = atsc_data::decode(x, self.fs, pilot_hz, sync, usize::MAX, &mut |at, p| packets.push((at, p)))?;
        Some(Stretch { mer_db, packets })
    }

    fn dvbt(&mut self, x: &[Complex32], limit: f64) -> Option<Stretch> {
        // the TPS are read once; after that only where the symbols are has to be found
        let known = self.sent.take().and_then(|p| {
            let t = ofdm::timing(x, &[p.n], &[p.n / p.g], (0.1 * self.fs) as usize)?;
            Some((p, ofdm::demodulate(x, &t), t))
        });
        let (p, sym, t) = match known {
            Some(k) => k,
            None => {
                let (_, sent, sym) = dvbt::look(x, self.fs, None)?;
                let p = sent?;
                (p, sym, ofdm::timing(x, &[p.n], &[p.n / p.g], (0.1 * self.fs) as usize)?)
            }
        };
        let mut out: Vec<(f64, Option<[u8; PACKET]>)> = Vec::new();
        let mer_db = dvbt_data::packets(&sym, p.mode, p.constellation, p.rate, &mut |_, per_symbol, packets| {
            for q in packets {
                let at = t.start + q.at as f64 / per_symbol as f64 * t.period;
                out.push((at, q.good.then_some(q.data)));
            }
            out.last().is_none_or(|l| l.0 < limit)
        })?;
        if out.iter().any(|p| p.1.is_some()) {
            self.sent = Some(p);
        }
        Some(Stretch { mer_db, packets: out })
    }
}

/// Packets kept to see where the next stretch goes on, and by how many the places may be out.
const TAIL: usize = 60;
const OFF: isize = 6;

/// The transport stream of a multiplex, out of stretches in their order.
#[derive(Default)]
pub struct Joined {
    pub demux: Demux,
    /// Where the last packet began in the stream, and the last ones.
    last: Option<f64>,
    tail: VecDeque<Option<[u8; PACKET]>>,
    pub good: u32,
    pub bad: u32,
}

impl Joined {
    pub fn new(system: System) -> Joined {
        Joined { demux: if system == System::Dtmb { Demux::of_dtmb() } else { Demux::new() }, ..Joined::default() }
    }

    /// The next stretch, which starts at sample `start` of the stream: the packets that are new.
    pub fn push<'a>(&mut self, start: u64, s: &'a Stretch) -> impl Iterator<Item = &'a [u8; PACKET]> + use<'a> {
        let n = s.packets.len();
        let first = if n < 2 { n } else { self.join(start, s) };
        s.packets[first..].iter().filter_map(|p| p.1.as_ref())
    }

    /// Which packet of the stretch is the first new one, those from it on taken in.
    fn join(&mut self, start: u64, s: &Stretch) -> usize {
        let n = s.packets.len();
        let apart = (s.packets[n - 1].0 - s.packets[0].0) / (n - 1) as f64;
        let place = |i: usize| start as f64 + s.packets[i].0;
        let first = match self.last {
            None => 0,
            Some(last) => {
                let near = (0..n).find(|&i| place(i) > last + apart / 2.0).unwrap_or(n) as isize;
                // the clocks may be a little out: the packets that came twice say exactly where the row goes on
                let same = |first: isize| {
                    let before = self.tail.iter().rev().enumerate();
                    before
                        .filter(|(k, p)| {
                            let twin = usize::try_from(first - 1 - *k as isize).ok().and_then(|i| s.packets.get(i));
                            // null packets are all alike
                            p.as_ref().zip(twin.and_then(|t| t.1.as_ref())).is_some_and(|(a, b)| a == b && (a[1] & 0x1F, a[2]) != (0x1F, 0xFF))
                        })
                        .count()
                };
                let best = (-OFF..=OFF).map(|o| (same(near + o), o)).max_by_key(|&(same, o)| (same, -o.abs())).unwrap_or((0, 0));
                (near + if best.0 >= 3 { best.1 } else { 0 }).clamp(0, n as isize) as usize
            }
        };
        for i in first..n {
            match &s.packets[i].1 {
                Some(p) => {
                    self.good += 1;
                    self.demux.push(p);
                }
                None => self.bad += 1,
            }
            self.tail.push_back(s.packets[i].1);
            self.last = Some(place(i));
        }
        while self.tail.len() > TAIL {
            self.tail.pop_front();
        }
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dvbt::synth::received;
    use crate::mpeg_ts::synth::Mux;

    /// A capture as the radio gives it.
    fn cs8(x: &[Complex32]) -> Vec<u8> {
        let peak = x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len() as f32;
        let gain = 30.0 / peak.sqrt();
        x.iter().flat_map(|v| [(v.re * gain).clamp(-127.0, 127.0) as i8 as u8, (v.im * gain).clamp(-127.0, 127.0) as i8 as u8]).collect()
    }

    /// The whole way: cut, decoded and joined, with every packet there once.
    fn watch(system: System, fs: f64, x: &[Complex32]) -> Joined {
        let mut slicer = Slicer::new(system, fs);
        let (mut a, mut b) = (StretchDecoder::new(system, fs), StretchDecoder::new(system, fs));
        let mut joined = Joined::new(system);
        let mut n = 0;
        for c in cs8(x).chunks(262_144) {
            slicer.push(c);
            while let Some((cut, at)) = slicer.take() {
                n += 1;
                let s = if n % 2 == 0 { &mut a } else { &mut b }.decode(&cut).expect("a stretch");
                assert_eq!(Stretch::from_bytes(&s.to_bytes()).as_ref(), Some(&s));
                let _ = joined.push(at, &s);
            }
        }
        assert!(n >= 2, "{n} stretches");
        joined
    }

    /// Samples the radio lost cost the stretches they are missing from, and no other.
    #[test]
    fn a_gap_spoils_only_the_stretches_that_hold_it() {
        let wide = 64e6 / 7.0;
        let p = dvbt::synth::Params { mode: 1, constellation: 1, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 0, cell_id: None };
        let mut dtmb = dtmb_data::synth::Source::new(Mux::example_dvbt(), 595, false, 2, 1, true).expect("a mode");
        for (system, fs, x) in [
            (System::Dvbt, wide, received(&dvbt::synth::signal(&p, 8.0, 2.7, 3), wide, 2_300.0, 25.0, 0.03, 4)),
            (System::Atsc, 48e6 / 7.0, atsc_data::synth::signal(48e6 / 7.0, 2.7, -1_400.0, -27.0, 0.05, 5)),
            (System::Dtmb, wide, received(&dtmb.signal(4.0), wide, 3_300.0, 22.0, 0.04, 6)),
        ] {
            let mut raw = cs8(&x);
            let (step, over) = system.seconds();
            // two gaps, so that each comes to one of two decoders: one early in a stretch, one late in it
            let gaps = [1.2 * step, 2.9 * step].map(|t| (t * fs) as usize);
            for (i, at) in gaps.iter().enumerate() {
                raw.drain(2 * (at - i * 3_001)..2 * (at - i * 3_001 + 3_001));
            }
            let mut slicer = Slicer::new(system, fs);
            slicer.push(&raw);
            let mut decoders = [StretchDecoder::new(system, fs), StretchDecoder::new(system, fs)];
            let mut n = 0;
            while let Some((cut, at)) = slicer.take() {
                let s = decoders[n % 2].decode(&cut);
                let held = gaps.iter().any(|&g| (at as usize..at as usize + ((step + over) * fs) as usize + 6_002).contains(&g));
                let bad = s.as_ref().map_or(usize::MAX, |s| s.packets.iter().filter(|p| p.1.is_none()).count());
                assert!(held || bad == 0, "{system:?}, stretch {n}: {bad} bad");
                n += 1;
            }
            assert!(n >= 5, "{system:?}: {n}");
        }
    }

    #[test]
    fn dvbt_goes_on_from_stretch_to_stretch() {
        let p = dvbt::synth::Params { mode: 1, constellation: 2, hierarchy: 0, cr_hp: 3, cr_lp: 0, guard: 0, cell_id: None };
        let fs = 64e6 / 7.0;
        let x = received(&dvbt::synth::signal(&p, 8.0, 1.3, 3), fs, 2_300.0, 31.0, 0.03, 4);
        let j = watch(System::Dvbt, fs, &x);
        assert!(j.good > 20_000 && j.bad == 0, "{} {}", j.good, j.bad);
        assert_eq!(j.demux.summary().errors, 0);
        assert_eq!(j.demux.summary().services.len(), 3);
    }

    #[test]
    fn dvbs_and_dvbs2_go_on_from_stretch_to_stretch() {
        use dvbs::synth::{Air, Live, Source};
        let air = Air { fs: 2.4e6, symbol_rate: 1e6, roll_off: 0.25, offset_hz: 31_000.0, drift_hz_s: 2_000.0, ppm: 14.0, snr_db: 11.0, wander: 10.0, inverted: false };
        for source in [Source::dvbs2(Mux::example_dvbt(), &[(8, false, true)], 1), Source::dvbs2(Mux::example_dvbt(), &[(14, true, false)], 1), Source::dvbs(Mux::example_dvbt(), 2)] {
            let roll_off = if matches!(source, Source::S { .. }) { 0.35 } else { 0.25 };
            let x = Live::new(source, Air { roll_off, ..air }, 5).next(2_400_000);
            let j = watch(System::parse("dvbs:1000000").unwrap(), air.fs, &x);
            assert!(j.good > 700 && j.bad == 0, "{} {}", j.good, j.bad);
            assert_eq!(j.demux.summary().errors, 0);
            assert_eq!(j.demux.summary().services.len(), 3);
        }
    }

    #[test]
    fn atsc_goes_on_from_stretch_to_stretch() {
        let fs = 48e6 / 7.0;
        let x = atsc_data::synth::signal(fs, 1.3, -1_400.0, -27.0, 0.05, 5);
        let j = watch(System::Atsc, fs, &x);
        assert!(j.good > 14_000 && j.bad == 0, "{} {}", j.good, j.bad);
        assert_eq!(j.demux.summary().errors, 0);
    }

    #[test]
    fn dtmb_goes_on_from_stretch_to_stretch() {
        let fs = 64e6 / 7.0;
        let mut source = dtmb_data::synth::Source::new(Mux::example_dvbt(), 945, true, 6, 1, true).expect("a mode");
        let x = received(&source.signal(1.6), fs, 3_300.0, 22.0, 0.04, 6);
        let j = watch(System::Dtmb, fs, &x);
        assert!(j.good > 15_000 && j.bad == 0, "{} {}", j.good, j.bad);
        assert_eq!(j.demux.summary().errors, 0);
    }
}
