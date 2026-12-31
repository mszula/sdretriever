//! Browser layer. wasm-bindgen turns Vec<f32> and &[u8] into Float32Array and Uint8Array (copies).

use std::collections::HashMap;

use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;
use wasm_bindgen::prelude::*;

use crate::filter::cs8_to_complex;
use crate::{classify, detector, features, fm, rds, rtl_sweep, sweep};

#[wasm_bindgen]
pub fn fft_size(fs: f64, bin_hz: f64) -> usize {
    sweep::fft_size(fs, bin_hz)
}

/// [lo, hi] in MHz rounded to a whole number of steps, as in hackrf_sweep.
#[wasm_bindgen]
pub fn sweep_range_mhz(lo_mhz: u32, hi_mhz: u32, step_mhz: u32) -> Vec<u32> {
    let (a, b) = sweep::sweep_range_mhz(lo_mhz, hi_mhz, step_mhz);
    vec![a, b]
}

#[wasm_bindgen]
pub struct HackrfSweep(sweep::SweepAssembler);

#[wasm_bindgen]
impl HackrfSweep {
    #[wasm_bindgen(constructor)]
    pub fn new(lo_mhz: u32, hi_mhz: u32, n_fft: usize, fs: f64) -> Self {
        Self(sweep::SweepAssembler::new(lo_mhz, hi_mhz, n_fft, fs))
    }
    pub fn push(&mut self, data: &[u8]) -> usize {
        self.0.push(data)
    }
    pub fn take_row(&mut self) -> Option<Vec<f32>> {
        self.0.take_row()
    }
    pub fn bins(&self) -> usize {
        self.0.bins()
    }
    pub fn bin_hz(&self) -> f64 {
        self.0.bin_hz()
    }
    pub fn start_hz(&self) -> f64 {
        self.0.start_hz()
    }
    pub fn blocks(&self) -> f64 {
        self.0.blocks() as f64
    }
    /// Several gains in one sweep (radio/sweep-gain.ts): see `SweepAssembler`.
    pub fn restart(&mut self, offset_db: f32, tier: u8) {
        self.0.restart(offset_db, tier)
    }
    pub fn set_tiers(&mut self, tiers: &[u8]) {
        self.0.set_tiers(tiers)
    }
    pub fn tier_done(&self) -> bool {
        self.0.tier_done()
    }
    /// RMS and clipped fraction of each 20 MHz step, in pairs.
    pub fn take_levels(&mut self) -> Vec<f32> {
        self.0.take_levels()
    }
    /// The radio's clock is `ppm` off (app/src/clock.ts): the rows are on the true scale from the next block on.
    pub fn set_clock(&mut self, ppm: f64) {
        self.0.set_clock(ppm)
    }
}

#[wasm_bindgen]
pub struct RtlSweep(rtl_sweep::RtlSweep);

#[wasm_bindgen]
impl RtlSweep {
    #[wasm_bindgen(constructor)]
    pub fn new(lo_hz: f64, hi_hz: f64, bin_hz: f64, n_fft: usize) -> Self {
        Self(rtl_sweep::RtlSweep::new(lo_hz, hi_hz, bin_hz, n_fft))
    }
    pub fn push(&mut self, iq: &[u8], center_hz: f64, fs: f64) {
        self.0.push(iq, center_hz, fs)
    }
    /// Interleaved float IQ (Airspy, Airspy HF+).
    pub fn push_f32(&mut self, iq: &[f32], center_hz: f64, fs: f64) {
        self.0.push_f32(iq, center_hz, fs)
    }
    pub fn take_row(&mut self) -> Vec<f32> {
        self.0.take_row()
    }
    pub fn snapshot(&self) -> Vec<f32> {
        self.0.snapshot()
    }
    pub fn bins(&self) -> usize {
        self.0.bins()
    }
    pub fn bin_hz(&self) -> f64 {
        self.0.bin_hz()
    }
    pub fn start_hz(&self) -> f64 {
        self.0.start_hz()
    }
    /// Bandwidth taken from one step, as a fraction of the sample rate.
    pub fn usable(&self) -> f64 {
        self.0.usable
    }
    /// How much around the middle of a step is left out for the receiver's DC spike, Hz to each side.
    pub fn set_dc_notch_hz(&mut self, hz: f64) {
        self.0.dc_notch_hz = hz;
    }
    /// dB taken off the steps pushed from now on (their gain above the reference).
    pub fn set_offset_db(&mut self, db: f32) {
        self.0.offset_db = db;
    }
}

/// Float IQ from a radio's own rate to the one asked for, piece by piece (see resample.rs).
#[wasm_bindgen]
pub struct Resampler(crate::resample::Resampler);

#[wasm_bindgen]
impl Resampler {
    #[wasm_bindgen(constructor)]
    pub fn new(from: f64, to: f64) -> Self {
        Self(crate::resample::Resampler::new(from, to))
    }
    /// The samples times `scale` in the format of an RTL-SDR's (u8 around 127.5, ±1 at the ends).
    pub fn push(&mut self, iq: &[f32], scale: f32) -> Vec<u8> {
        crate::resample::to_u8(&self.push_f32(iq), scale)
    }
    pub fn push_f32(&mut self, iq: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        self.0.push(iq, &mut out);
        out
    }
}

/// A band of a recording, piece by piece, as a radio tuned to it would give it (see retune.rs).
#[wasm_bindgen]
pub struct Retuner(crate::retune::Retuner);

#[wasm_bindgen]
impl Retuner {
    #[wasm_bindgen(constructor)]
    pub fn new(from: f64, to: f64, offset_hz: f64) -> Self {
        Self(crate::retune::Retuner::new(from, to, offset_hz))
    }
    pub fn push(&mut self, iq: &[f32]) -> Vec<f32> {
        self.0.push(iq).to_vec()
    }
    /// The samples times `scale` as HackRF gives them (int8).
    pub fn push_cs8(&mut self, iq: &[f32], scale: f32) -> Vec<u8> {
        crate::retune::to_cs8(self.0.push(iq), scale)
    }
}

/// Analysis result: arrays to draw and the list of signals.
#[wasm_bindgen]
pub struct Analysis(detector::Analysis);

#[wasm_bindgen]
impl Analysis {
    pub fn mean(&self) -> Vec<f32> {
        self.0.mean.clone()
    }
    pub fn max(&self) -> Vec<f32> {
        self.0.max.clone()
    }
    pub fn floor(&self) -> Vec<f32> {
        self.0.floor.clone()
    }
    pub fn sweeps(&self) -> usize {
        self.0.sweeps
    }
    pub fn signals(&self) -> Result<JsValue, JsValue> {
        serde_wasm_bindgen::to_value(&self.0.signals).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

#[wasm_bindgen]
pub struct Detector(detector::Detector);

#[wasm_bindgen]
impl Detector {
    #[wasm_bindgen(constructor)]
    pub fn new(bins: usize, start_hz: f64, bin_hz: f64, capacity: usize) -> Self {
        Self(detector::Detector::new(bins, start_hz, bin_hz, capacity))
    }
    pub fn push(&mut self, row: &[f32]) {
        self.0.push(row)
    }
    pub fn sweeps(&self) -> usize {
        self.0.sweeps()
    }
    pub fn clear(&mut self) {
        self.0.clear()
    }
    pub fn set_baseline(&mut self, mean_db: &[f32]) {
        self.0.set_baseline(mean_db)
    }
    pub fn clear_baseline(&mut self) {
        self.0.clear_baseline()
    }
    pub fn has_baseline(&self) -> bool {
        self.0.has_baseline()
    }
    pub fn analyze(&self) -> Analysis {
        Analysis(self.0.analyze())
    }
}

/// Worth a Bluetooth LE attempt: packets (not on all the time) about as wide as a 1 Mb/s GFSK channel.
fn ble_candidate(f: &features::Features, fs: f64) -> bool {
    fs >= 2.0e6 && f.envelope.duty < 0.9 && (0.3e6..=3.0e6).contains(&(f.width_hz as f64))
}

/// Worth a Mode S attempt: rare pulse trains (a frame is 64 or 120 µs) at least half a megahertz wide.
fn adsb_candidate(f: &features::Features, fs: f64) -> bool {
    fs >= 2.0e6 && f.envelope.duty < 0.5 && f.envelope.burst_ms <= 0.5 && f.width_hz >= 0.5e6
}

/// Worth a DECT attempt: bursts about as wide as a 1.728 MHz DECT channel.
fn dect_candidate(f: &features::Features, fs: f64) -> bool {
    fs >= 3.0e6 && f.envelope.duty < 0.9 && (0.5e6..=2.5e6).contains(&(f.width_hz as f64))
}

/// Worth listening for speech: anything narrow that is not broadcast FM (the speech test decides).
fn am_candidate(c: &classify::Classification, f: &features::Features) -> bool {
    f.width_hz < 30e3 && !c.class.starts_with("fm_broadcast")
}

/// A GSM base station's broadcast carrier among the 200 kHz channels the target covers (the sweep knows its bins
/// to ~100 kHz): the channel with the most synchronisation bursts, if any had one.
fn gsm_report(iq: &[Complex32], fs: f64, center_hz: f64, off: f64, width: f64, f: &features::Features) -> Option<crate::gsm::Report> {
    let hz = center_hz + off;
    let in_band = [(869e6, 894e6), (925e6, 960e6), (1805e6, 1880e6), (1930e6, 1990e6)].iter().any(|&(lo, hi)| (lo..=hi).contains(&hz))
        // the railways' channels are open to short-range devices elsewhere: only a carrier that never stops, as a
        // broadcast carrier does not, is worth the search
        || ((918e6..925e6).contains(&hz) && f.envelope.duty > 0.9);
    // a GSM carrier is ~200 kHz; wider is LTE or UMTS sharing the band
    if !in_band || fs < 1e6 || (iq.len() as f64) < 0.5 * fs || f.width_hz as f64 > 1.2e6 {
        return None;
    }
    let half = width.max(200e3) / 2.0 + 100e3;
    let first = ((hz - half) / 200e3).ceil() as i64;
    let last = ((hz + half) / 200e3).floor() as i64;
    // nearest channels first; a cell that named itself ends the search
    let mut chans: Vec<f64> = (first..=last).map(|k| k as f64 * 200e3 - center_hz).filter(|o| o.abs() < fs / 2.0 - 150e3).collect();
    chans.sort_by(|a, b| (a - off).abs().total_cmp(&(b - off).abs()));
    let mut best: Option<crate::gsm::Report> = None;
    for o in chans.into_iter().take(6) {
        let Some(r) = crate::gsm::report(iq, fs, o).filter(|r| r.sch_ok > 0) else { continue };
        let done = r.mcc.is_some();
        if best.as_ref().is_none_or(|b| (r.bcch_ok, r.sch_ok) > (b.bcch_ok, b.sch_ok)) {
            best = Some(r);
        }
        if done {
            break;
        }
    }
    best
}

/// Worth a TETRA attempt: a channel about 25 kHz wide.
fn tetra_candidate(f: &features::Features) -> bool {
    (10e3..=40e3).contains(&(f.width_hz as f64))
}

/// Beacons on the 2.4 GHz channel nearest `target_hz` (then its neighbours) in a 20 MS/s capture: the first
/// channel that names a network, else the one with the most DSSS bursts.
fn wifi_report(iq: &[Complex32], fs: f64, center_hz: f64, target_hz: f64) -> Option<crate::wifi::Report> {
    use crate::wifi::{channel_hz, channel_of};
    if (fs - crate::wifi::FS).abs() > 1.0 {
        return None;
    }
    // 5 and 6 GHz: the app centres the capture on a 20 MHz channel (the primary one carries the beacons)
    if (4900e6..7125e6).contains(&center_hz) {
        return ((target_hz - center_hz).abs() <= 45e6).then(|| crate::wifi::report(iq, fs, 0.0)).flatten();
    }
    if !(2400e6..2500e6).contains(&target_hz) {
        return None;
    }
    let mut chans: Vec<u8> = (1..=14).filter(|&c| (channel_hz(c) - center_hz).abs() <= 6e6).collect();
    let near = channel_of(target_hz);
    chans.sort_by_key(|&c| (channel_hz(c) - channel_hz(near)).abs() as i64);
    let mut best: Option<crate::wifi::Report> = None;
    for c in chans.into_iter().take(3) {
        let Some(r) = crate::wifi::report(iq, fs, channel_hz(c) - center_hz) else { continue };
        if !r.networks.is_empty() {
            // the beacons say which channel they are on: off by one, the weaker ones are lost, so look there
            let said = r.networks[0].channel.filter(|&s| s != c && (1..=14).contains(&s) && (channel_hz(s) - center_hz).abs() <= 6e6);
            if let Some(again) = said.and_then(|s| crate::wifi::report(iq, fs, channel_hz(s) - center_hz)) {
                if again.networks.len() >= r.networks.len() {
                    return Some(again);
                }
            }
            return Some(r);
        }
        if best.as_ref().is_none_or(|b| r.dsss > b.dsss) {
            best = Some(r);
        }
    }
    best
}

/// DAB in a 2.048 MS/s capture centred on a Band III block (the app centres DAB captures on the block).
fn dab_report(iq: &[Complex32], fs: f64, center_hz: f64, target_hz: f64) -> Option<Option<crate::dab::Report>> {
    let band = (170e6..=242e6).contains(&target_hz) || (1450e6..=1495e6).contains(&target_hz);
    if (fs - crate::dab::FS).abs() > 1.0 || !band || (target_hz - center_hz).abs() > 0.8e6 {
        return None; // no attempt
    }
    Some(crate::dab::report(iq, fs, 0.0))
}

/// A TV multiplex: what the whole channel looks like, and what its signalling said: P1 symbols when it is DVB-T2,
/// TPS when DVB-T, TMCC when ISDB-T, field syncs when ATSC 1.0, bootstraps when ATSC 3.0, frame headers when DTMB.
struct Multiplex {
    features: features::Features,
    classification: classify::Classification,
    dvbt2: Option<crate::dvbt2::Report>,
    dvbt: Option<crate::dvbt::Report>,
    isdbt: Option<crate::isdbt::Report>,
    atsc: Option<crate::atsc::Report>,
    atsc3: Option<crate::atsc3::Report>,
    dtmb: Option<crate::dtmb::Report>,
    video: Option<crate::video::Report>,
}

/// FEC blocks a look at a DVB-T2 multiplex decodes at most, on the way to the names of its services: about a second
/// in the browser. A look that misses the SDT names fewer; the next one may catch it.
const T2_BLOCKS: usize = 96;
/// The same for DVB-T, in bits out of Viterbi: about as many as T2's blocks carry.
const DVBT_BITS: usize = 4_000_000;
/// The same for DVB-S and DVB-S2, in bits of the transport stream: half a second of a wide carrier, as their services' names
/// may come that rarely. It stops as soon as it has them.
const DVBS_BITS: usize = 12_000_000;
/// The same for DTMB, in packets of the transport stream.
const DTMB_PACKETS: usize = 6_000;

/// The TV multiplex in a capture at a TV channel's elementary rate (8/7 of the channel's width), centred on the
/// channel. The sweep breaks a multiplex into a dozen narrow pieces: one look at the channel answers for them all.
fn multiplex(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Multiplex> {
    let width = [6e6, 7e6, 8e6].into_iter().find(|w| (fs - w * 8.0 / 7.0).abs() < 10.0)?;
    let dvbt2 = crate::dvbt2::report_with_data(iq, fs, 0.0, T2_BLOCKS);
    let features = features::analyze(iq, fs, 0.0, width * 0.95);
    let mut classification = classify::classify(&features);
    let (mut dvbt, mut isdbt, mut atsc) = (None, None, None);
    let atsc3 = if dvbt2.is_none() { crate::atsc3::report(iq, fs, center_hz) } else { None };
    if let Some(r) = &dvbt2 {
        classify::confirm_dvbt2(&mut classification, r);
    } else if let Some(r) = &atsc3 {
        classify::confirm_atsc3(&mut classification, r);
    } else if classification.class == "ofdm_dvbt" {
        let tu = features.ofdm.as_ref().map(|o| o.tu_us);
        dvbt = crate::dvbt::report_with_data(iq, fs, tu, DVBT_BITS);
        if let Some(r) = &dvbt {
            classify::confirm_dvbt(&mut classification, r);
        } else {
            isdbt = crate::isdbt::report(iq, fs, tu);
            if let Some(r) = &isdbt {
                classify::confirm_isdbt(&mut classification, r);
            }
        }
    } else if width == 6e6 {
        // 8VSB is a single carrier: the looks name it nothing in particular
        atsc = crate::atsc::report_with_data(iq, fs);
        if let Some(r) = &atsc {
            classify::confirm_atsc(&mut classification, r);
        }
    }
    // DTMB's 3780 carriers have no guard interval that repeats, so it looks like nothing in particular too
    let none_yet = dvbt2.is_none() && dvbt.is_none() && isdbt.is_none() && atsc.is_none() && atsc3.is_none();
    let dtmb = if none_yet { crate::dtmb::report_with_data(iq, fs, DTMB_PACKETS) } else { None };
    if let Some(r) = &dtmb {
        classify::confirm_dtmb(&mut classification, r);
    }
    // a channel that is no digital multiplex may still carry analogue TV (or video in FM)
    let mut video = None;
    if !matches!(classification.class, "dvbt2" | "ofdm_dvbt" | "dvbt" | "isdbt" | "atsc" | "atsc3" | "dtmb") {
        video = crate::video::report(iq, fs, 0.0, width);
        if let Some(r) = &video {
            classify::confirm_video(&mut classification, r);
        }
    }
    classify::realistic(&mut classification, center_hz);
    matches!(classification.class, "dvbt2" | "ofdm_dvbt" | "dvbt" | "isdbt" | "atsc" | "atsc3" | "dtmb" | "analog_tv" | "fm_video")
        .then_some(Multiplex { features, classification, dvbt2, dvbt, isdbt, atsc, atsc3, dtmb, video })
}

/// Looks for CDR beside the FM stations among `out`, and around the targets that nothing named: its bands lie up to 200 kHz
/// from the centre of a channel, and the sweep may have found them on their own.
fn beside_fm(iq: &[Complex32], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64], out: &mut [Identified]) {
    let channel = |hz: f64| (hz / 100e3).round() * 100e3;
    let in_band = |hz: &f64| crate::cdr::BAND_HZ.contains(hz);
    let nameless = |o: &Identified| unproven(o.classification.class) && o.channel_hz.is_none();
    // the stations first: a signal found beside one accounts for its bands
    let mut places: Vec<f64> = Vec::new();
    for (o, off) in out.iter().zip(offsets).filter(|(o, _)| o.classification.class.starts_with("fm_broadcast")) {
        places.push(channel(o.channel_hz.or(o.freq_hz).unwrap_or(center_hz + off)));
    }
    for ((_, off), _) in out.iter().zip(offsets).zip(widths).filter(|((o, _), w)| nameless(o) && **w <= 500e3) {
        places.extend([0.0, 174e3, -174e3, 125e3, -125e3].map(|d| channel(center_hz + off + d)));
    }
    if !places.iter().any(in_band) {
        return;
    }
    let Some(finder) = crate::cdr::Finder::new(iq, fs) else { return };
    let mut found: Vec<(f64, crate::cdr::Report)> = Vec::new();
    let mut tried: Vec<f64> = Vec::new();
    for hz in places.into_iter().filter(in_band) {
        if tried.contains(&hz) || found.iter().any(|(at, _)| (hz - at).abs() < 250e3) {
            continue;
        }
        tried.push(hz);
        found.extend(finder.report(iq, hz - center_hz).map(|r| (hz, r)));
    }
    for (hz, r) in found {
        for (o, off) in out.iter_mut().zip(offsets) {
            let at = center_hz + off;
            if o.classification.class.starts_with("fm_broadcast") {
                if o.channel_hz.is_some_and(|c| (c - hz).abs() < 50e3) || (at - hz).abs() < 50e3 {
                    o.cdr = Some(r.clone());
                }
            } else if nameless(o) && (at - hz).abs() < 0.5 * r.span_hz as f64 + 30e3 {
                let mut c = o.classification.clone();
                classify::confirm_cdr(&mut c, &r);
                let place = Identified { freq_hz: Some(center_hz + r.freq_offset_hz), channel_hz: Some(hz), cdr: Some(r.clone()), ..Identified::new(std::mem::take(&mut o.key), o.features.clone(), c) };
                *o = place;
            }
        }
    }
}

/// Looks for HD Radio in the sidebands of the FM stations among `out`, and between what may be two of its sidebands that
/// the sweep found on their own: their middles are 164 kHz from the station.
fn hd_radio(iq: &[Complex32], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64], out: &mut [Identified]) {
    const SIDE_HZ: f64 = 164e3;
    let mut finder = None;
    let mut found: Vec<(f64, Option<crate::hdradio::Station>)> = Vec::new();
    let mut look = |hz: f64| -> Option<crate::hdradio::Station> {
        if let Some((_, r)) = found.iter().find(|(at, _)| (hz - at).abs() < 50e3) {
            return r.clone();
        }
        let finder = finder.get_or_insert_with(|| crate::hdradio::Finder::new(iq, fs));
        let r = finder.as_ref().and_then(|f| f.report(iq, hz - center_hz));
        found.push((hz, r.clone()));
        r
    };
    for (o, off) in out.iter_mut().zip(offsets).filter(|(o, _)| o.classification.class.starts_with("fm_broadcast")) {
        o.hd = look(o.channel_hz.or(o.freq_hz).unwrap_or(center_hz + off));
    }
    for ((o, off), w) in out.iter_mut().zip(offsets).zip(widths) {
        let at = center_hz + off;
        if !unproven(o.classification.class) || o.channel_hz.is_some() || *w > 500e3 || !(87e6..108.5e6).contains(&at) {
            continue;
        }
        let places = [-SIDE_HZ, SIDE_HZ, 0.0].map(|d| ((at + d) / 100e3).round() * 100e3);
        if let Some((hz, r)) = places.into_iter().find_map(|hz| Some((hz, look(hz)?))) {
            let mut c = o.classification.clone();
            classify::confirm_hd_radio(&mut c, &r);
            *o = Identified { freq_hz: Some(hz), channel_hz: Some(hz), hd: Some(r), ..Identified::new(std::mem::take(&mut o.key), o.features.clone(), c) };
        }
    }
}

/// A name that no code or checksum bears out: from the features, or from the rhythm of speech.
fn unproven(class: &str) -> bool {
    classify::by_features(class) || class.starts_with("ofdm") || matches!(class, "carrier" | "am" | "fm_wide" | "am_voice" | "am_broadcast" | "fm_voice")
}

/// One target's result from an IQ capture.
#[derive(Serialize)]
struct Identified {
    key: String,
    features: features::Features,
    classification: classify::Classification,
    rds: Option<rds::Station>,
    /// Confirmed carriers inside the target (a merged target can hold several operators' carriers).
    lte: Vec<crate::lte::Carrier>,
    ble: Option<crate::ble::Report>,
    adsb: Option<crate::adsb::Report>,
    tetra: Option<crate::tetra::Cell>,
    dect: Option<crate::dect::Report>,
    am: Option<crate::am::Report>,
    wifi: Option<crate::wifi::Report>,
    dab: Option<crate::dab::Report>,
    dvbt2: Option<crate::dvbt2::Report>,
    /// DVB-T's TPS, ISDB-T's TMCC, ATSC 1.0's field syncs, DTMB's frame headers: the multiplex that fills the channel.
    dvbt: Option<crate::dvbt::Report>,
    isdbt: Option<crate::isdbt::Report>,
    atsc: Option<crate::atsc::Report>,
    atsc3: Option<crate::atsc3::Report>,
    dtmb: Option<crate::dtmb::Report>,
    vor: Option<crate::vor::Report>,
    gsm: Option<crate::gsm::Report>,
    dmr: Option<crate::dmr::Summary>,
    /// D-STAR, YSF, P25, NXDN, dPMR or M17.
    voice: Option<crate::voice::Summary>,
    sonde: Option<crate::sonde::Sonde>,
    vdl2: Option<crate::vdl2::Summary>,
    lora: Option<crate::lora::Report>,
    meters: Option<crate::wmbus::Report>,
    /// 5G cells inside the target, also on carriers LTE shares with them.
    nr: Vec<crate::nr::Cell>,
    /// 3G carriers inside the target, each with its strongest cell.
    umts: Vec<crate::umts::Cell>,
    acars: Option<crate::acars::Summary>,
    /// Aircraft's data link on short waves, where a capture is long enough for a burst.
    hfdl: Option<crate::hfdl::Summary>,
    ais: Option<crate::ais::Summary>,
    /// Zigbee and Thread networks nearer to this target than to any other in the capture.
    wpan: Option<crate::wpan::Report>,
    /// Z-Wave networks nearer to this target than to any other in the capture.
    zwave: Option<crate::zwave::Report>,
    sigfox: Option<crate::sigfox::Report>,
    elrs: Option<crate::elrs::Report>,
    nbiot: Option<crate::nbiot::Cell>,
    /// Bluetooth Classic connections nearer to this target than to any other in the capture.
    btc: Option<crate::btc::Report>,
    /// Public audio broadcasts and drones heard in Bluetooth LE anywhere in the capture; they are not the target.
    announced: Option<crate::ble::Report>,
    /// Aircraft on ADS-L nearer to this target than to any other in the capture.
    adsl: Option<crate::adsl::Report>,
    /// POCSAG or FLEX: what the network is, without addresses or messages.
    pager: Option<crate::pager::Summary>,
    eot: Option<crate::eot::Report>,
    /// Distress beacons nearer to this target than to any other in the capture.
    sarsat: Option<crate::sarsat::Report>,
    /// Platforms of Argos, the same way.
    argos: Option<crate::argos::Report>,
    uat: Option<crate::uat::Report>,
    meteor: Option<crate::meteor::Report>,
    /// A geostationary weather satellite on 1.69 GHz.
    geosat: Option<crate::geosat::Report>,
    /// DVB-S and DVB-S2: television from satellites and from radio amateurs.
    dvbs: Option<crate::dvbs::Report>,
    orbcomm: Option<crate::orbcomm::Report>,
    /// Analogue FM voice: speech, and the CTCSS tone or DCS code under it.
    nfm: Option<crate::nfm::Report>,
    /// A picture sent as sound: its mode. The picture is `SstvListener`'s.
    sstv: Option<crate::sstv::Report>,
    /// DME or TACAN pulse pairs: a beacon's replies or an aircraft's interrogations.
    dme: Option<crate::dme::Report>,
    /// Iridium's ring alerts: satellites and beams, the pages only counted.
    iridium: Option<crate::iridium::Report>,
    /// GPS satellites found by their codes on L1, and how well each is heard.
    gnss: Option<crate::gnss::Sky>,
    /// A pulse radar, from a pulse capture.
    radar: Option<crate::radar::Report>,
    /// 802.11p on 5.9 GHz: vehicles and roadside units, counted by kind.
    v2x: Option<crate::v2x::Report>,
    /// Digital selective calling on VHF channel 70: ships' and coast stations' calls, never a distress position.
    dsc: Option<crate::dsc::Report>,
    mpt1327: Option<crate::mpt1327::Report>,
    r09: Option<crate::r09::Report>,
    tetrapol: Option<crate::tetrapol::Report>,
    /// The tone that rescuers home in on, on 121.5 and 243 MHz.
    homing: Option<crate::homing::Beacon>,
    /// Packet radio at 9600 bit/s (G3RUH): who sends AX.25 frames to whom, not what.
    packet: Option<crate::g3ruh::Report>,
    /// DRM on the long, medium and short waves: the multiplex and its services' labels.
    drm: Option<crate::drm::Report>,
    /// CDR, China's digital radio: beside this FM station, or the signal this target is a part of.
    cdr: Option<crate::cdr::Report>,
    /// HD Radio in the sidebands of this FM station, or the station that this target is a sideband of.
    hd: Option<crate::hdradio::Station>,
    /// Analogue video, AM or FM: its lines, colour and sound. The picture is `PictureListener`'s.
    video: Option<crate::video::Report>,
    /// The carrier or channel centre measured in the capture, Hz (the sweep only knows its 100 kHz bin).
    freq_hz: Option<f64>,
    /// That frequency on the service's channel raster, when the class has one and it is close.
    channel_hz: Option<f64>,
    /// A narrow signal's width, measured in the capture around `freq_hz`, Hz (the sweep's comes from bins tens of kHz
    /// wide and can be many times the signal's).
    width_hz: Option<f64>,
    /// How far the strongest steady thing at a narrow target stands over what surrounds it, dB (about 0: there is nothing).
    stands_db: Option<f32>,
}

impl Identified {
    /// A result that says only what the target looks like.
    fn new(key: String, features: features::Features, classification: classify::Classification) -> Self {
        Self {
            key,
            features,
            classification,
            rds: None,
            lte: Vec::new(),
            ble: None,
            adsb: None,
            tetra: None,
            dect: None,
            am: None,
            wifi: None,
            dab: None,
            dvbt2: None,
            dvbt: None,
            isdbt: None,
            atsc: None,
            atsc3: None,
            dtmb: None,
            vor: None,
            gsm: None,
            dmr: None,
            voice: None,
            sonde: None,
            vdl2: None,
            lora: None,
            meters: None,
            nr: Vec::new(),
            umts: Vec::new(),
            acars: None,
            hfdl: None,
            ais: None,
            wpan: None,
            zwave: None,
            sigfox: None,
            elrs: None,
            nbiot: None,
            btc: None,
            announced: None,
            adsl: None,
            pager: None,
            eot: None,
            sarsat: None,
            argos: None,
            uat: None,
            meteor: None,
            geosat: None,
            dvbs: None,
            orbcomm: None,
            nfm: None,
            sstv: None,
            dme: None,
            iridium: None,
            gnss: None,
            radar: None,
            v2x: None,
            dsc: None,
            mpt1327: None,
            r09: None,
            tetrapol: None,
            homing: None,
            packet: None,
            drm: None,
            cdr: None,
            hd: None,
            video: None,
            freq_hz: None,
            channel_hz: None,
            width_hz: None,
            stands_db: None,
        }
    }
}

/// A result as the app gets it: with the constellation of the decoder that read the target, or the eye of its
/// Gaussian FSK.
#[derive(Serialize)]
struct Sent<'a> {
    #[serde(flatten)]
    identified: &'a Identified,
    constellation: Option<crate::constellation::Constellation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    eye: Option<crate::constellation::Eye>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    carrier_constellations: Vec<crate::constellation::Constellation>,
}

impl Identified {
    /// Where the symbols lay, from the decoder that read this target (one that demodulates and read something).
    fn constellation(&self) -> Option<crate::constellation::Constellation> {
        let own = |c: Option<&crate::constellation::Constellation>| c.cloned();
        own(self.tetra.as_ref().and_then(|r| r.constellation.as_ref()))
            .or_else(|| self.dmr.as_ref().and_then(|r| r.constellation()))
            .or_else(|| self.vdl2.as_ref().and_then(|r| r.constellation()))
            .or_else(|| self.hfdl.as_ref().and_then(|r| r.constellation()))
            .or_else(|| own(self.iridium.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.meteor.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.geosat.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.dvbs.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.orbcomm.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.wifi.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.wpan.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.zwave.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.sigfox.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.uat.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.v2x.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.dab.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.drm.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.cdr.as_ref().and_then(|r| r.constellation.as_ref())))
            .or_else(|| own(self.dvbt2.as_ref().and_then(|r| r.data.as_ref()?.constellation.as_ref())))
            .or_else(|| own(self.dtmb.as_ref().and_then(|r| r.cells.as_ref())))
            .or_else(|| own(self.dvbt.as_ref().and_then(|r| r.cells.as_ref())))
            .or_else(|| own(self.isdbt.as_ref().and_then(|r| r.cells.as_ref())))
            .or_else(|| own(self.atsc.as_ref().and_then(|r| r.levels.as_ref())))
            .or_else(|| own(self.atsc3.as_ref().and_then(|r| r.cells.as_ref())))
            .or_else(|| own(self.nbiot.as_ref().and_then(|c| c.constellation.as_ref())))
            .or_else(|| self.voice.as_ref().and_then(|r| r.constellation()))
            .or_else(|| self.pager.as_ref().and_then(|r| r.constellation()))
            // what the signal alone suggested, while no decoder has named it
            .or_else(|| self.features.symbols.as_ref().filter(|_| classify::by_features(self.classification.class))?.constellation.clone())
    }

    /// The eye of Gaussian FSK, from the decoder that read this target.
    fn eye(&self) -> Option<crate::constellation::Eye> {
        let own = |e: Option<&crate::constellation::Eye>| e.cloned();
        own(self.gsm.as_ref().and_then(|r| r.eye.as_ref()))
            .or_else(|| own(self.dect.as_ref().and_then(|r| r.eye.as_ref())))
            .or_else(|| own(self.ble.as_ref().and_then(|r| r.eye.as_ref())))
            .or_else(|| own(self.ais.as_ref().and_then(|r| r.eye.as_ref())))
            .or_else(|| own(self.sonde.as_ref().and_then(|r| r.eye.as_ref())))
            .or_else(|| own(self.zwave.as_ref().and_then(|r| r.eye.as_ref())))
            .or_else(|| own(self.tetrapol.as_ref().and_then(|r| r.eye.as_ref())))
    }

    /// LTE, 5G and 3G read every carrier in the capture, so each constellation goes with its carrier's frequency: the
    /// app gives a signal the one of the carrier it is on.
    fn carrier_constellations(&self) -> Vec<crate::constellation::Constellation> {
        use crate::constellation::Constellation;
        let on = |c: Option<&Constellation>, hz: f64| c.map(|c| Constellation { freq_hz: Some(hz), ..c.clone() });
        self.lte
            .iter()
            .filter_map(|c| on(c.cell.as_ref()?.constellation.as_ref(), c.freq_hz))
            .chain(self.nr.iter().filter_map(|c| on(c.constellation.as_ref(), c.freq_hz)))
            .chain(self.umts.iter().filter_map(|c| on(c.constellation.as_ref(), c.freq_hz)))
            .collect()
    }

    fn sent(&self) -> Sent<'_> {
        let carrier_constellations = self.carrier_constellations();
        Sent { identified: self, constellation: self.constellation(), eye: self.eye(), carrier_constellations }
    }
}

/// The nearest point of `origin + k·step` within `tol`.
fn snap(f: f64, origin: f64, step: f64, tol: f64) -> Option<f64> {
    let c = origin + ((f - origin) / step).round() * step;
    ((f - c).abs() <= tol).then_some(c)
}

/// Zigbee and Thread networks in a capture from the 2.4 GHz band, each with the target nearest to its channel. A
/// Wi-Fi channel covers several of theirs, so they usually turn up in captures made for something else.
fn wpan_reports(iq: &[Complex32], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64]) -> Vec<Option<crate::wpan::Report>> {
    let mut out = vec![None; offsets.len()];
    if fs < 4e6 || !(2395e6..=2490e6).contains(&center_hz) {
        return out;
    }
    let Some(r) = crate::wpan::report(iq, fs, center_hz) else { return out };
    for n in r.networks {
        let at = crate::wpan::channel_hz(n.channel) - center_hz;
        let gap = |i: &usize| ((offsets[*i] - at).abs() - widths[*i] / 2.0).max(0.0);
        let Some(i) = (0..offsets.len()).min_by(|a, b| gap(a).total_cmp(&gap(b))) else { continue };
        let own = out[i].get_or_insert(crate::wpan::Report { networks: Vec::new(), packets: 0, seconds: r.seconds, constellation: None });
        own.packets += n.packets;
        own.networks.push(n);
    }
    for r in out.iter_mut().flatten() {
        r.constellation = crate::wpan::constellation(&r.networks);
    }
    out
}

/// Z-Wave networks in a capture, each with the target it is on: one a network's channel does not touch is left alone.
fn zwave_reports(iq: &[Complex32], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64]) -> Vec<Option<crate::zwave::Report>> {
    let mut out = vec![None; offsets.len()];
    let near = |i: usize, at: f64| ((offsets[i] - at).abs() - widths[i] / 2.0).max(0.0);
    // narrow packets where some country has a channel
    let could = |(off, w): (&f64, &f64)| *w < 600e3 && crate::zwave::in_range(center_hz + off - w / 2.0 - 60e3, center_hz + off + w / 2.0 + 60e3);
    if !offsets.iter().zip(widths).any(could) {
        return out;
    }
    let Some(r) = crate::zwave::scan(iq, fs, center_hz) else { return out };
    for n in r.networks {
        let at = n.freq_hz - center_hz;
        let Some(i) = (0..offsets.len()).min_by(|&a, &b| near(a, at).total_cmp(&near(b, at))).filter(|&i| near(i, at) < 60e3) else { continue };
        out[i].get_or_insert(crate::zwave::Report { networks: Vec::new(), constellation: None, eye: None }).networks.push(n);
    }
    for r in out.iter_mut().flatten() {
        (r.constellation, r.eye) = (crate::zwave::constellation(&r.networks), crate::zwave::eye(&r.networks));
    }
    out
}

/// ExpressLRS links in a capture, each with every target that has one of its channels in it.
fn elrs_reports(iq: &[Complex32], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64]) -> Vec<Option<crate::elrs::Report>> {
    let mut out = vec![None; offsets.len()];
    // what is much narrower than a channel is something else with the link passing over it
    let could = |i: usize| widths[i] > 250e3 && crate::elrs::in_range(center_hz + offsets[i] - widths[i] / 2.0, center_hz + offsets[i] + widths[i] / 2.0);
    if !(0..offsets.len()).any(could) {
        return out;
    }
    let Some(r) = crate::elrs::scan(iq, fs, center_hz) else { return out };
    for (i, out) in out.iter_mut().enumerate().filter(|(i, _)| could(*i)) {
        let on = |f: &f64| (f - center_hz - offsets[i]).abs() < widths[i] / 2.0 + 100e3;
        let links: Vec<_> = r.links.iter().filter(|l| l.channels.iter().any(on)).cloned().collect();
        *out = (!links.is_empty()).then_some(crate::elrs::Report { links });
    }
    out
}

/// Sigfox messages in a capture, each with the target its first transmission is on.
fn sigfox_reports(iq: &[Complex32], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64]) -> Vec<Option<crate::sigfox::Report>> {
    let mut out = vec![None; offsets.len()];
    let near = |i: usize, at: f64| ((offsets[i] - at).abs() - widths[i] / 2.0).max(0.0);
    // a hundred hertz or six, though what the sweep saw may be a few of its bins wide
    let could = |(off, w): (&f64, &f64)| *w < 100e3 && crate::sigfox::in_range(center_hz + off - w / 2.0, center_hz + off + w / 2.0);
    if !offsets.iter().zip(widths).any(could) {
        return out;
    }
    let Some(r) = crate::sigfox::scan(iq, fs, center_hz) else { return out };
    for m in r.messages {
        let at = m.freq_hz - center_hz;
        let Some(i) = (0..offsets.len()).min_by(|&a, &b| near(a, at).total_cmp(&near(b, at))).filter(|&i| near(i, at) < 20e3) else { continue };
        out[i].get_or_insert(crate::sigfox::Report { messages: Vec::new(), constellation: None }).messages.push(m);
    }
    for r in out.iter_mut().flatten() {
        r.constellation = crate::sigfox::constellation(&r.messages);
    }
    out
}

/// Bluetooth Classic connections in a capture from the 2.4 GHz band, each with the target nearest to one of the
/// channels it was heard on: they hop over the whole band, so a connection has no place of its own.
fn btc_reports(iq: &[Complex32], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64]) -> Vec<Option<crate::btc::Report>> {
    let mut out = vec![None; offsets.len()];
    if fs < 4e6 || !(2395e6..=2490e6).contains(&center_hz) {
        return out;
    }
    let Some(r) = crate::btc::report(iq, fs, center_hz) else { return out };
    for p in r.piconets {
        let gap = |i: usize, ch: u8| ((offsets[i] - (2402e6 + 1e6 * ch as f64 - center_hz)).abs() - widths[i] / 2.0).max(0.0);
        let nearest = |i: usize| p.channels.iter().map(|&ch| gap(i, ch)).fold(f64::INFINITY, f64::min);
        let Some(i) = (0..offsets.len()).min_by(|&a, &b| nearest(a).total_cmp(&nearest(b))) else { continue };
        let own = out[i].get_or_insert(crate::btc::Report { piconets: Vec::new(), packets: 0, inquiry: r.inquiry, channels_heard: r.channels_heard, seconds: r.seconds });
        own.packets += p.packets;
        own.piconets.push(p);
    }
    out
}

/// Bluetooth LE's advertising on every channel in a wide capture from the 2.4 GHz band; None when the capture is not one.
fn ble_scan_of(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Vec<crate::ble::Packet>> {
    (fs >= 10e6 && (2395e6..=2490e6).contains(&center_hz)).then(|| crate::ble::scan(iq, fs, center_hz))
}

/// What a scan says of a target: all of it when the target is on an advertising channel, because what goes on elsewhere
/// began there, else what is on the target's own channel. What is wider than a few channels is something else, with
/// Bluetooth in it.
fn ble_of_target(packets: &[crate::ble::Packet], seconds: f64, hz: f64, width: f64) -> Option<crate::ble::Report> {
    if width >= 4e6 {
        return None;
    }
    let on = |p: &&crate::ble::Packet| (crate::ble::channel_hz(p.channel) - hz).abs() <= (width / 2.0).max(1e6);
    let own: Vec<_> = packets.iter().filter(on).cloned().collect();
    if own.iter().any(|p| p.channel >= 37) { crate::ble::summed(packets, seconds) } else { crate::ble::summed(&own, seconds) }
}

/// The public broadcasts and the drones of a scan, with the target nearest to a channel they were heard on.
fn announced_reports(packets: Option<&[crate::ble::Packet]>, seconds: f64, center_hz: f64, offsets: &[f64], widths: &[f64]) -> Vec<Option<crate::ble::Report>> {
    let mut out = vec![None; offsets.len()];
    let Some(r) = packets.and_then(|p| crate::ble::summed(p, seconds)).and_then(crate::ble::Report::public) else { return out };
    let gap = |i: usize| r.channels.iter().map(|&c| ((offsets[i] - (crate::ble::channel_hz(c) - center_hz)).abs() - widths[i] / 2.0).max(0.0)).fold(f64::INFINITY, f64::min);
    if let Some(i) = (0..offsets.len()).min_by(|&a, &b| gap(a).total_cmp(&gap(b))) {
        out[i] = Some(r);
    }
    out
}

/// Aircraft on ADS-L in a capture, each with the target it is on.
fn adsl_reports(iq: &[Complex32], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64]) -> Vec<Option<crate::adsl::Report>> {
    let mut out = vec![None; offsets.len()];
    let near = |i: usize, at: f64| ((offsets[i] - at).abs() - widths[i] / 2.0).max(0.0);
    let could = |(off, w): (&f64, &f64)| *w < 600e3 && crate::adsl::in_range(center_hz + off - w / 2.0 - 60e3, center_hz + off + w / 2.0 + 60e3);
    if !offsets.iter().zip(widths).any(could) {
        return out;
    }
    let Some(r) = crate::adsl::scan(iq, fs, center_hz) else { return out };
    for a in r.aircraft {
        let at = a.freq_hz - center_hz;
        let Some(i) = (0..offsets.len()).min_by(|&x, &y| near(x, at).total_cmp(&near(y, at))).filter(|&i| near(i, at) < 100e3) else { continue };
        let own = out[i].get_or_insert(crate::adsl::Report { aircraft: Vec::new(), packets: 0, times: Vec::new(), other: 0, seconds: r.seconds });
        own.packets += a.packets;
        own.aircraft.push(a);
    }
    out
}

/// The vehicles on 5.9 GHz in a capture. Each channel is read once, however many pieces of it are targets.
struct Vehicles<'a> {
    iq: &'a [Complex32],
    fs: f64,
    center_hz: f64,
    /// 802.11p's channels read so far.
    channels: HashMap<u16, Option<crate::v2x::Report>>,
    /// C-V2X, anywhere in the capture.
    sidelink: Option<Option<crate::v2x::Report>>,
}

impl Vehicles<'_> {
    /// Those on the channel of a target.
    fn near(&mut self, off: f64, w: f64) -> Option<crate::v2x::Report> {
        let (iq, fs, center_hz) = (self.iq, self.fs, self.center_hz);
        let hz = center_hz + off;
        if !(5850e6..=5930e6).contains(&hz) || ![1.0, 2.0].iter().any(|k| (fs - k * crate::v2x::FS).abs() < 1.0) {
            return None;
        }
        // 802.11p's channels (10 MHz apart, 5860–5920 MHz) that the capture holds whole, nearest the target first
        let reach = fs / 2.0 - 5e6 + 1e3;
        let mut at: Vec<f64> = (0..7).map(|k| 5860e6 + 10e6 * k as f64 - center_hz).filter(|a| a.abs() <= reach && (a - off).abs() <= w / 2.0 + 5e6).collect();
        at.sort_by(|a, b| (a - off).abs().total_cmp(&(b - off).abs()));
        let packets = at.into_iter().find_map(|a| {
            let channel = crate::v2x::channel_of(center_hz + a);
            self.channels.entry(channel).or_insert_with(|| crate::v2x::report(iq, fs, center_hz, a)).clone()
        });
        packets.or_else(|| {
            let r = self.sidelink.get_or_insert_with(|| crate::cv2x::report(iq, fs, center_hz)).as_ref()?;
            let half = crate::cv2x::width_hz(r.channel) / 2.0;
            ((5000e6 + 5e6 * r.channel as f64 - hz).abs() <= half + w / 2.0).then(|| r.clone())
        })
    }
}

/// Recognises signals in IQ captures. Keeps RDS per target key, so a station's name and RadioText fill in
/// over several captures.
#[wasm_bindgen]
pub struct Identifier {
    rds: HashMap<String, rds::Accumulator>,
    warnings: HashMap<String, crate::lte_warnings::Warnings>,
}

#[wasm_bindgen]
impl Identifier {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self { rds: HashMap::new(), warnings: HashMap::new() }
    }

    /// `cs8` captured at `fs` around `center_hz`; targets as offsets from the centre and widths (Hz), with keys.
    pub fn identify(
        &mut self,
        cs8: &[u8],
        fs: f64,
        center_hz: f64,
        offsets: &[f64],
        widths: &[f64],
        keys: Vec<String>,
    ) -> Result<JsValue, JsValue> {
        // plain objects and null for None, as the app's types expect (and as JSON export keeps them)
        let identified = self.identified(cs8, fs, center_hz, offsets, widths, keys);
        let out: Vec<Sent> = identified.iter().map(Identified::sent).collect();
        out.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// What `identify` says of each target, before it becomes plain objects.
    fn identified(&mut self, cs8: &[u8], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64], keys: Vec<String>) -> Vec<Identified> {
        let mut iq = cs8_to_complex(cs8);
        // HackRF's DC spike
        let mean = iq.iter().sum::<Complex32>() / iq.len().max(1) as f32;
        for v in &mut iq {
            *v -= mean;
        }
        let mut out = Vec::new();
        let tv = multiplex(&iq, fs, center_hz);
        let mut wpans = wpan_reports(&iq, fs, center_hz, offsets, widths);
        let mut zwaves = zwave_reports(&iq, fs, center_hz, offsets, widths);
        let mut sigfoxes = sigfox_reports(&iq, fs, center_hz, offsets, widths);
        let mut elrses = elrs_reports(&iq, fs, center_hz, offsets, widths);
        let mut btcs = btc_reports(&iq, fs, center_hz, offsets, widths);
        let seconds = iq.len() as f64 / fs;
        let advertising = ble_scan_of(&iq, fs, center_hz);
        let mut announcements = announced_reports(advertising.as_deref(), seconds, center_hz, offsets, widths);
        let mut adsls = adsl_reports(&iq, fs, center_hz, offsets, widths);
        // as wide as the app has a narrow target at most (NARROW_MAX_HZ in store.ts)
        let narrow = |w: f64| w <= 1.2e6;
        let mut vehicles = Vehicles { iq: &iq, fs, center_hz, channels: HashMap::new(), sidelink: None };
        let steady = if widths.iter().any(|&w| narrow(w)) { features::Steady::new(&iq, fs) } else { None };
        for (i, ((off, w), key)) in offsets.iter().zip(widths).zip(keys).enumerate() {
            if let Some(m) = tv.as_ref().filter(|_| off.abs() <= fs * 7.0 / 16.0) {
                out.push(Identified {
                    freq_hz: m.dvbt2.as_ref().and_then(|r| r.p1.first()).map(|p| center_hz + p.freq_offset_hz).or(m.video.as_ref().map(|v| center_hz + v.carrier_offset_hz)),
                    channel_hz: (m.dvbt2.is_some() || m.dvbt.is_some() || m.isdbt.is_some() || m.atsc.is_some() || m.atsc3.is_some() || m.dtmb.is_some() || m.video.is_some()).then_some(center_hz),
                    video: m.video.clone(),
                    dvbt2: m.dvbt2.clone(),
                    dvbt: m.dvbt.clone(),
                    isdbt: m.isdbt.clone(),
                    atsc: m.atsc.clone(),
                    atsc3: m.atsc3.clone(),
                    dtmb: m.dtmb.clone(),
                    ..Identified::new(key, m.features.clone(), m.classification.clone())
                });
                continue;
            }
            let mut f = features::analyze(&iq, fs, *off, *w);
            if (3e6..30e6).contains(&(center_hz + off)) && *w < 150e3 && f.sweep.is_none() && f.snr_db > 6.0 {
                let own = if f.width_hz > 4e3 { f.width_hz as f64 } else { *w };
                let (x, fs_x) = features::channelize(&iq, fs, off + f.centre_hz.unwrap_or(0.0) as f64, own.min(*w));
                f.sweep = crate::chirp::slow(&x, fs_x);
            }
            let mut classification = classify::classify(&f);
            classify::name_sweep(&mut classification, &f, center_hz + *off, *w);
            let rds = f.fm.as_ref().filter(|fm| !fm.groups.is_empty()).and_then(|fm| {
                let acc = self.rds.entry(key.clone()).or_insert_with(rds::Accumulator::new);
                acc.add(&fm.groups);
                acc.station()
            });
            // vehicles above Wi-Fi's channels first: C-V2X has LTE's symbol, and the search for base stations takes long
            let on_the_road = center_hz + off >= 5895e6 && vehicles.near(*off, *w).is_some();
            // OFDM with LTE's symbol: confirm with the PSS/SSS and read the cell IDs
            let mut lte = if classification.class == "ofdm_lte_nr" && !on_the_road {
                crate::lte::carriers_in(&iq, fs, center_hz, *off - *w / 2.0, *off + *w / 2.0)
            } else {
                Vec::new()
            };
            // MIB and SIB1 of the strongest cell: the MIB needs only the middle 1.08 MHz inside the capture,
            // SIB1 the whole carrier (the app re-centres the capture when it is cut off)
            for c in lte.iter_mut() {
                let at = c.freq_hz - center_hz;
                if let Some(best) = c.cells.first().filter(|_| at.abs() < fs * 0.375 - 0.6e6) {
                    c.cell = crate::lte_cell::read(&iq, fs, at, Some(best.pci), Some(best.tdd));
                    c.settle_band();
                }
            }
            if lte.iter().any(|c| !c.cells.is_empty()) {
                classify::confirm_lte(&mut classification, &lte);
            }
            // 3G, outside the LTE carriers: both repeat themselves every 10 ms
            let umts = if *w > 1.2e6 && !on_the_road {
                let taken: Vec<(f64, f64)> = lte.iter().filter(|c| !c.cells.is_empty()).map(|c| (c.freq_hz - center_hz, c.occupied_hz.max(1.08e6) / 2.0)).map(|(at, half)| (at - half, at + half)).collect();
                crate::umts::cells(&iq, fs, center_hz, *off - *w / 2.0, *off + *w / 2.0, &taken)
            } else {
                Vec::new()
            };
            if !umts.is_empty() {
                classify::confirm_umts(&mut classification, &umts);
            }
            // 5G: its synchronisation block, wherever it sits in the carrier (rarely in the middle)
            let nr = if on_the_road || !umts.is_empty() && *w < 6e6 {
                Vec::new()
            } else if *w > 1.2e6 || classification.class == "ofdm_lte_nr" || classification.class == "lte" {
                crate::nr::cells(&iq, fs, center_hz, *off - *w / 2.0, *off + *w / 2.0)
            } else {
                Vec::new()
            };
            if !nr.is_empty() {
                classify::confirm_nr(&mut classification, &nr);
            }
            // short pulse trains: try Mode S, then Bluetooth LE advertising; the CRC decides
            let adsb = if adsb_candidate(&f, fs) { crate::adsb::report(&iq, fs, center_hz, *off) } else { None };
            if let Some(r) = &adsb {
                classify::confirm_adsb(&mut classification, r);
            }
            // the packets on the other channels come after what shares those: Wi-Fi, Zigbee, Bluetooth Classic
            let mut elsewhere = None;
            let ble = if adsb.is_none() && ble_candidate(&f, fs) {
                let near = crate::ble::report(&iq, fs, *off);
                match advertising.as_ref().and_then(|p| ble_of_target(p, seconds, center_hz + off, *w)) {
                    Some(r) if r.channels.iter().any(|&c| c >= 37) => Some(crate::ble::Report { eye: near.and_then(|r| r.eye), ..r }),
                    r => {
                        elsewhere = r;
                        near
                    }
                }
            } else {
                None
            };
            if let Some(r) = &ble {
                classify::confirm_ble(&mut classification, r);
            }
            // pulse pairs in the DME band: a beacon, a TACAN, or an aircraft asking
            let dme = if adsb.is_none() && ble.is_none() && (961.5e6..=1213.5e6).contains(&(center_hz + off)) { crate::dme::report(&iq, fs, center_hz, *off) } else { None };
            if let Some(r) = &dme {
                classify::confirm_dme(&mut classification, r);
            }
            let tetra = if tetra_candidate(&f) { crate::tetra::cell(&iq, fs, *off) } else { None };
            if let Some(t) = &tetra {
                classify::confirm_tetra(&mut classification, t);
            }
            let dect = if adsb.is_none() && ble.is_none() && dect_candidate(&f, fs) {
                crate::dect::report(&iq, fs, *off).filter(|r| r.crc_ok > 0 || !r.bases.is_empty())
            } else {
                None
            };
            if let Some(r) = &dect {
                classify::confirm_dect(&mut classification, r);
            }
            // DRM where broadcasters use it, before AM: an OFDM channel up to 20 kHz wide with three pilot tones, then
            // the CRCs of its FAC and SDC
            let drm_at = *off + f.centre_hz.unwrap_or(0.0) as f64;
            let short_wave = center_hz + off < 30e6 && narrow(*w) && iq.len() as f64 / fs >= 0.8;
            let mut drm = if short_wave && f.width_hz < 40e3 { crate::drm::report(&iq, fs, drm_at) } else { None };
            if let Some(r) = &drm {
                classify::confirm_drm(&mut classification, r);
            }
            let am_at = (tetra.is_none() && drm.is_none() && am_candidate(&classification, &f)).then(|| crate::am::carrier_offset(&iq, fs, *off));
            let am = am_at.and_then(|at| crate::am::analyse(&iq, fs, at));
            if let Some(r) = &am {
                classify::confirm_am(&mut classification, r, center_hz + am_at.unwrap_or(*off));
            }
            let homing = am_at.filter(|_| classify::exists("homing", center_hz + off)).and_then(|at| crate::homing::report(&iq, fs, at, center_hz + at));
            if let Some(b) = &homing {
                classify::confirm_homing(&mut classification, b);
            }
            // A stronger station in the same target hides the DRM one from the features. It is this target's when no other
            // target is nearer, and an AM broadcaster stays what it is
            if short_wave && drm.is_none() && classification.class != "am_broadcast" {
                let nearest = |at: f64| offsets.iter().all(|o| (at - off).abs() <= (at - o).abs());
                drm = crate::drm::find(&iq, fs, *off, *w).filter(|r| nearest(r.reference_offset_hz));
                if let Some(r) = &drm {
                    classify::confirm_drm(&mut classification, r);
                }
            }
            // aircraft's data link on short waves: a burst lasts two seconds and more, which few captures do
            let (lo, hi) = (center_hz + off - w / 2.0, center_hz + off + w / 2.0);
            let hfdl = if short_wave && drm.is_none() && iq.len() as f64 / fs >= 2.4 && crate::hfdl::in_range(lo, hi) {
                let nearest = |at: f64| offsets.iter().all(|o| (at - off).abs() <= (at - o).abs());
                crate::hfdl::report(&iq, fs, center_hz, *off, w / 2.0).filter(|s| s.channels_hz.iter().any(|c| nearest(c - center_hz)))
            } else {
                None
            };
            if let Some(s) = &hfdl {
                classify::confirm_hfdl(&mut classification, s);
            }
            let am = am.filter(|_| drm.is_none() && hfdl.is_none());
            // a voice without a carrier, where nothing else was read
            let unread = classify::by_features(classification.class) || matches!(classification.class, "carrier" | "am");
            let voices = unread && classify::exists("ssb_voice", center_hz + off) && narrow(*w);
            let ssb = if voices {
                let nearest = |at: f64| offsets.iter().all(|o| (at - off).abs() <= (at - o).abs());
                crate::ssb::report(&iq, fs, *off, *w, nearest)
            } else {
                None
            };
            if let Some(r) = &ssb {
                classify::confirm_ssb(&mut classification, r);
            }
            let wifi = if adsb.is_none() && ble.is_none() { wifi_report(&iq, fs, center_hz, center_hz + off) } else { None };
            if let Some(r) = &wifi {
                classify::confirm_wifi(&mut classification, r);
            }
            let dab = dab_report(&iq, fs, center_hz, center_hz + off);
            if let Some(r) = &dab {
                classify::confirm_dab(&mut classification, r.as_ref());
            }
            let dab = dab.flatten();
            // a long narrow capture where one of the navigation beacons may be
            let vor = crate::vor::Service::at(center_hz + off).filter(|_| iq.len() as f64 / fs >= 5.0);
            let vor = vor.and_then(|s| crate::vor::report_of(s, &iq, fs, *off, (w / 2.0).max(15e3))).filter(|r| r.kind.is_some());
            if let Some(r) = &vor {
                classify::confirm_vor(&mut classification, r);
            }
            // narrow channels where professional radio works: DMR's sync patterns
            let hz = center_hz + off;
            let mut dmr = if f.width_hz < 40e3 && [(136e6, 174e6), (400e6, 480e6), (806e6, 941e6)].iter().any(|&(lo, hi)| (lo..=hi).contains(&hz)) {
                // the sweep knows the channel only to its bin: the strongest line nearby is inside it
                let at = crate::am::carrier_offset(&iq, fs, *off);
                crate::dmr::report(&iq, fs, at).filter(|s| s.bursts >= 3)
            } else {
                None
            };
            // The amateurs' digital voice, P25, NXDN and dPMR, on the same kind of channels. DMR's sync turns up in M17
            // and YSF now and then, so without a call or a colour code they are asked too, and win
            let sure = dmr.as_ref().is_some_and(|s| !s.calls.is_empty() || !s.colour_codes.is_empty());
            let voice = if !sure && f.width_hz < 40e3 && [(66e6, 88e6), (136e6, 174e6), (380e6, 512e6), (746e6, 941e6), (1240e6, 1300e6)].iter().any(|&(lo, hi)| (lo..=hi).contains(&hz)) {
                crate::voice::report(&iq, fs, crate::am::carrier_offset(&iq, fs, *off))
            } else {
                None
            };
            if let Some(s) = &voice {
                dmr = None;
                classify::confirm_voice(&mut classification, s);
            }
            if let Some(s) = &dmr {
                classify::confirm_dmr(&mut classification, s);
            }
            // the end-of-train devices of North America's freight trains on their channel
            let narrow_centre = || crate::am::channel_centre(&iq, fs, *off, 9e3);
            let long = iq.len() as f64 / fs >= 0.3;
            let eot_at = (f.width_hz < 40e3 && long && (hz - crate::eot::CHANNEL_HZ).abs() < 30e3).then(narrow_centre);
            let eot = eot_at.and_then(|at| crate::eot::report(&iq, fs, at));
            if let Some(r) = &eot {
                classify::confirm_eot(&mut classification, r);
            }
            // distress beacons and Argos, in the bands that are theirs all over the world
            let covers = |(lo, hi): (f64, f64)| long && hz + w / 2.0 > lo && hz - w / 2.0 < hi && (lo - center_hz).min(center_hz - hi) > -fs / 2.0;
            let nearest = |at: f64| offsets.iter().all(|o| (at - hz).abs() <= (at - center_hz - o).abs());
            let sarsat = covers(crate::sarsat::BAND_HZ).then(|| crate::sarsat::report(&iq, fs, center_hz)).flatten().and_then(|mut r| {
                r.beacons.retain(|b| nearest(b.hz));
                (!r.beacons.is_empty()).then_some(r)
            });
            if let Some(r) = &sarsat {
                classify::confirm_sarsat(&mut classification, r);
            }
            let argos = covers(crate::argos::BAND_HZ).then(|| crate::argos::report(&iq, fs, center_hz)).flatten().and_then(|mut r| {
                r.platforms.retain(|p| nearest(p.hz));
                (!r.platforms.is_empty()).then_some(r)
            });
            if let Some(r) = &argos {
                classify::confirm_argos(&mut classification, r);
            }
            // utility meters on their channels, wherever the target covers them: 868.95 MHz (modes T and C) and the
            // 169.4 MHz band (mode N), where land mobile radio works elsewhere. A capture there holds the pagers and
            // radios next to mode N's channels too, and the sweep may join them into one detection: a telegram within
            // 30 kHz of the target's peak names it at once, one further off only if nothing else answers there
            let (n_lo, n_hi) = crate::wmbus::N_BAND_HZ;
            let tc = (hz - crate::wmbus::CHANNEL_HZ).abs() < w / 2.0 + 150e3;
            let heard = if tc || (n_lo - w / 2.0 - 10e3..=n_hi + w / 2.0 + 10e3).contains(&hz) { crate::wmbus::report(&iq, fs, center_hz) } else { None };
            let telegrams = |near: bool| {
                heard.clone().and_then(|mut r| {
                    r.telegrams.retain(|t| match (t.mode, (center_hz + t.offset_hz - hz).abs()) {
                        ("N", d) => if near { d < 30e3 } else { d >= 30e3 && d < w / 2.0 + 10e3 },
                        _ => near && tc,
                    });
                    (!r.telegrams.is_empty()).then_some(r)
                })
            };
            let near_meters = telegrams(true);
            if let Some(r) = &near_meters {
                classify::confirm_meters(&mut classification, r);
            }
            // ships' digital selective calls on channel 70, the same everywhere; channels 69 and 71, 50 kHz away, carry
            // speech
            let dsc = if f.width_hz < 40e3 && long && (hz - crate::dsc::CHANNEL_HZ).abs() < 30e3 { crate::dsc::report(&iq, fs, center_hz) } else { None };
            if let Some(r) = &dsc {
                classify::confirm_dsc(&mut classification, r);
            }
            // the control channel of an analogue trunked network, where land mobile radio works
            let trunked = [(66e6, 88e6), (136e6, 225e6), (300e6, 512e6), (806e6, 960e6)];
            let unread = sarsat.is_none() && argos.is_none() && dmr.is_none() && voice.is_none() && eot.is_none() && near_meters.is_none() && dsc.is_none();
            let mpt_at = (unread && f.width_hz < 40e3 && long && trunked.iter().any(|&(lo, hi)| (lo..=hi).contains(&hz))).then(|| eot_at.unwrap_or_else(narrow_centre));
            // or of a digital one, TETRAPOL's
            let tetrapol = mpt_at.and_then(|at| crate::tetrapol::report(&iq, fs, at));
            if let Some(r) = &tetrapol {
                classify::confirm_tetrapol(&mut classification, r);
            }
            let mpt1327 = mpt_at.filter(|_| tetrapol.is_none()).and_then(|at| crate::mpt1327::report(&iq, fs, at));
            if let Some(r) = &mpt1327 {
                classify::confirm_mpt1327(&mut classification, r);
            }
            // or buses and trams that tell the traffic lights they are coming
            let r09 = mpt_at.filter(|_| tetrapol.is_none() && mpt1327.is_none()).and_then(|at| crate::r09::report(&iq, fs, at));
            if let Some(r) = &r09 {
                classify::confirm_r09(&mut classification, r);
            }
            let quiet = unread && mpt1327.is_none() && tetrapol.is_none() && r09.is_none();
            // pagers where they work: POCSAG's and FLEX's words pass a BCH code
            let paging = [(25e6, 54e6), (66e6, 88e6), (136e6, 175e6), (400e6, 512e6), (901e6, 902e6), (929e6, 932e6), (940e6, 941e6)];
            let pager_at = (quiet && f.width_hz < 40e3 && long && paging.iter().any(|&(lo, hi)| (lo..=hi).contains(&hz)))
                .then(|| eot_at.or(mpt_at).unwrap_or_else(narrow_centre));
            let pager = pager_at.and_then(|at| crate::pager::report(&iq, fs, at));
            if let Some(s) = &pager {
                classify::confirm_pager(&mut classification, s);
            }
            // packet radio at 9600 bit/s in the amateur bands, satellites' telemetry among it: AX.25 frames whose FCS
            // holds
            let amateur = [(144e6, 148e6), (219e6, 225e6), (420e6, 450e6), (902e6, 928e6), (1240e6, 1300e6)];
            let packet_at = (quiet && pager.is_none() && f.width_hz < 40e3 && long && amateur.iter().any(|&(lo, hi)| (lo..=hi).contains(&hz)))
                .then(|| pager_at.unwrap_or_else(narrow_centre));
            let packet = packet_at.and_then(|at| crate::g3ruh::report(&iq, fs, at));
            if let Some(r) = &packet {
                classify::confirm_packet(&mut classification, r);
            }
            let meters = near_meters.or_else(|| telegrams(false).filter(|_| quiet && pager.is_none() && packet.is_none()));
            if let Some(r) = meters.as_ref().filter(|_| classification.class != "wmbus") {
                classify::confirm_meters(&mut classification, r);
            }
            // radiosondes: 400–406 MHz, frames a second apart (a 1.5 s capture mostly holds one). Radio amateurs' balloons in
            // their bands, where a packet takes longer than that, but its beginning says what it is
            let weather = (400e6..=406.1e6).contains(&hz) && sarsat.is_none() && argos.is_none();
            let (sonde, unnamed_sonde) = if f.width_hz < 40e3 && (weather || packet_at.is_some() && packet.is_none() && meters.is_none()) {
                let l = crate::sonde::heard(&iq, fs, crate::am::carrier_offset(&iq, fs, *off));
                let kind = l.unnamed();
                (l.sondes.into_iter().next(), kind)
            } else if quiet && (60e3..300e3).contains(&f.width_hz) && amateur.iter().any(|&(lo, hi)| (lo..=hi).contains(&hz)) && crate::wenet::there(&iq, fs, *off) {
                // or with their pictures, on a channel much wider
                let l = crate::sonde::heard(&iq, fs, *off);
                (l.sondes.into_iter().next(), Some("Wenet"))
            } else {
                (None, None)
            };
            if let Some(s) = &sonde {
                classify::confirm_sonde(&mut classification, s);
            } else if let Some(kind) = unnamed_sonde {
                classify::confirm_unnamed_sonde(&mut classification, kind);
            }
            // analogue FM voice where two-way radio works, in what no digital mode claimed: its squelch tone or code, or
            // speech
            let fm_bands = [(25e6, 88e6), (136e6, 174e6), (216e6, 225e6), (380e6, 512e6), (806e6, 960e6), (1240e6, 1300e6)];
            let analogue = quiet && meters.is_none() && pager.is_none() && packet.is_none() && sonde.is_none() && unnamed_sonde.is_none() && tetra.is_none() && !am.as_ref().is_some_and(|a| a.speech);
            let fm_at = (analogue && f.width_hz < 40e3 && long && fm_bands.iter().any(|&(lo, hi)| (lo..=hi).contains(&hz))).then(|| pager_at.unwrap_or_else(narrow_centre));
            // a picture in the place of the speech
            let sstv = fm_at.and_then(|at| crate::sstv::report(&iq, fs, at));
            if let Some(r) = &sstv {
                classify::confirm_sstv(&mut classification, r);
            }
            let nfm = fm_at.filter(|_| sstv.is_none()).and_then(|at| crate::nfm::report(&iq, fs, at));
            if let Some(r) = &nfm {
                classify::confirm_fm_voice(&mut classification, r);
            }
            // VDL2 in the aeronautical data link band: Europe's channels the target covers
            let vdl2 = if (136.65e6..=137.05e6).contains(&hz) && iq.len() as f64 / fs >= 0.3 {
                [136.725e6, 136.775e6, 136.875e6, 136.975e6]
                    .iter()
                    .map(|c| c - center_hz)
                    .filter(|o| (o - off).abs() <= w / 2.0 + 60e3 && o.abs() < fs / 2.0 - 20e3)
                    .filter_map(|o| crate::vdl2::report(&iq, fs, o))
                    .max_by_key(|s| s.frames)
            } else {
                None
            };
            if let Some(v) = &vdl2 {
                classify::confirm_vdl2(&mut classification, v);
            }
            // ACARS on the airband's 25 kHz channels: AM like the voice around it, but the block check tells
            let acars = if vdl2.is_none() && f.width_hz < 40e3 && (118e6..=137e6).contains(&hz) && iq.len() as f64 / fs >= 0.3 {
                crate::acars::report(&iq, fs, center_hz, am_at.unwrap_or_else(|| crate::am::carrier_offset(&iq, fs, *off)))
            } else {
                None
            };
            if let Some(s) = &acars {
                classify::confirm_acars(&mut classification, s);
            }
            // the satellites of 137-138 MHz: Meteor's LRPT is 120 kHz wide, Orbcomm's channels a few kHz
            let sats = vdl2.is_none() && acars.is_none() && long && (137e6..=138e6).contains(&hz);
            let meteor = if sats && f.width_hz > 50e3 { crate::meteor::report(&iq, fs, *off) } else { None };
            if let Some(r) = &meteor {
                classify::confirm_meteor(&mut classification, r);
            }
            // a sweep's bins are coarse beside a channel of a few kHz: the decoder starts from the carrier itself
            let orbcomm_at = (sats && meteor.is_none() && f.width_hz < 25e3).then(narrow_centre);
            let orbcomm = orbcomm_at.and_then(|at| crate::orbcomm::report(&iq, fs, at));
            if let Some(r) = &orbcomm {
                classify::confirm_orbcomm(&mut classification, r);
            }
            // the weather satellites that stay over one place: 130 kHz wide and more, where all of them send
            let geosat = if long && *w > 60e3 && sonde.is_none() && (crate::geosat::BAND_HZ.0..=crate::geosat::BAND_HZ.1).contains(&hz) { crate::geosat::report(&iq, fs, *off) } else { None };
            if let Some(r) = &geosat {
                classify::confirm_geosat(&mut classification, r);
            }
            // UAT on its one channel, wherever the target covers it
            let uat_at = crate::uat::CHANNEL_HZ - center_hz;
            let uat = if (hz - crate::uat::CHANNEL_HZ).abs() < w / 2.0 + 700e3 && uat_at.abs() < fs / 2.0 - 650e3 { crate::uat::report(&iq, fs, uat_at) } else { None };
            if let Some(r) = &uat {
                classify::confirm_uat(&mut classification, r);
            }
            // Iridium: the ring alerts' channel when the target is near it, else the bursts around the target
            let ira_at = crate::iridium::CHANNEL_HZ - center_hz;
            let iridium = if long && (1616e6..=1626.6e6).contains(&hz) {
                let near = (hz - crate::iridium::CHANNEL_HZ).abs() < w / 2.0 + 300e3 && ira_at.abs() < fs / 2.0 - 130e3;
                crate::iridium::report(&iq, fs, if near { ira_at } else { *off })
            } else {
                None
            };
            if let Some(r) = &iridium {
                classify::confirm_iridium(&mut classification, r);
            }
            // navigation satellites under the noise, wherever the target reaches their band and the capture holds it; not
            // beside a jammer
            let bands = if classification.class != "gnss_jammer" { &crate::gnss::Band::ALL[..] } else { &[] };
            let gnss = bands
                .iter()
                .filter(|b| b.near(hz, *w))
                .find_map(|&b| b.sky(&iq, fs, center_hz).filter(|s| !s.satellites.is_empty()).inspect(|s| classify::confirm_gnss(&mut classification, b, s)));
            // vehicles on 5.9 GHz, by 802.11p or by C-V2X
            let v2x = if wifi.is_none() { vehicles.near(*off, *w) } else { None };
            if let Some(r) = &v2x {
                classify::confirm_v2x(&mut classification, r);
            }
            // both channels together are 70 kHz wide
            let (ais, ais_hz) = if f.width_hz < 100e3 { crate::ais::report(&iq, fs, center_hz, *off, *w).unzip() } else { (None, None) };
            if let Some(s) = &ais {
                classify::confirm_ais(&mut classification, s);
            }
            let gsm = gsm_report(&iq, fs, center_hz, *off, *w, &f);
            if let Some(r) = &gsm {
                classify::confirm_gsm(&mut classification, r);
            }
            // NB-IoT: a cellular carrier one resource block wide, on its own or beside an LTE carrier
            let nbiot = if gsm.is_none() && tetra.is_none() && dmr.is_none() && voice.is_none() && pager.is_none() && uat.is_none() && nfm.is_none() && sstv.is_none() && *w < 600e3 && crate::nbiot::in_bands(hz) && iq.len() as f64 / fs >= 0.3 {
                let half = w.max(180e3) / 2.0 + 60e3;
                crate::nbiot::carrier(&iq, fs, center_hz, off - half, off + half)
            } else {
                None
            };
            if let Some(cell) = &nbiot {
                classify::confirm_nbiot(&mut classification, cell);
            }
            let zwave = zwaves[i].take().filter(|_| meters.is_none());
            if let Some(r) = &zwave {
                classify::confirm_zwave(&mut classification, r);
            }
            let sigfox = sigfoxes[i].take().filter(|_| meters.is_none() && zwave.is_none());
            if let Some(r) = &sigfox {
                classify::confirm_sigfox(&mut classification, r);
            }
            let adsl = adsls[i].take().filter(|_| meters.is_none() && zwave.is_none() && sigfox.is_none());
            if let Some(r) = &adsl {
                classify::confirm_adsl(&mut classification, r);
            }
            // LoRa where it works anywhere: a preamble of chirps, and the header or the whole packet read. Not in what
            // another decoder read already: the search takes a second
            let claimed = lte.iter().any(|c| !c.cells.is_empty()) || tetra.is_some() || dmr.is_some() || voice.is_some() || sonde.is_some() || unnamed_sonde.is_some() || gsm.is_some() || meters.is_some() || zwave.is_some() || sigfox.is_some() || adsl.is_some() || nbiot.is_some() || !nr.is_empty() || !umts.is_empty() || pager.is_some() || eot.is_some() || sarsat.is_some() || argos.is_some() || uat.is_some() || meteor.is_some() || geosat.is_some() || orbcomm.is_some() || nfm.is_some() || sstv.is_some() || dme.is_some() || iridium.is_some() || v2x.is_some() || dsc.is_some() || mpt1327.is_some() || r09.is_some() || tetrapol.is_some() || homing.is_some() || packet.is_some();
            let elrs = elrses[i].take().filter(|_| !claimed);
            if let Some(r) = &elrs {
                classify::confirm_elrs(&mut classification, r);
            }
            let lora = if !claimed && elrs.is_none() && *w < 700e3 && crate::lora::in_bands(hz) {
                let (half, lim) = (w / 2.0 + 150e3, fs * 0.45);
                crate::lora::report(&iq, fs, (off - half).max(-lim), (off + half).min(lim))
            } else {
                None
            };
            if let Some(r) = &lora {
                classify::confirm_lora(&mut classification, r);
            }
            // a Wi-Fi channel or a Bluetooth packet stays what it is, whoever else is heard on it
            let wpan = wpans[i].take();
            if let Some(r) = wpan.as_ref().filter(|_| wifi.is_none() && ble.is_none() && !classification.class.contains("wifi")) {
                classify::confirm_wpan(&mut classification, r);
            }
            // what is wider than a few of its channels is something else, with a connection hopping through it
            let btc = btcs[i].take();
            if let Some(r) = btc.as_ref().filter(|_| *w < 4e6 && wifi.is_none() && ble.is_none() && wpan.is_none() && !classification.class.contains("wifi")) {
                classify::confirm_btc(&mut classification, r);
            }
            // Bluetooth LE that goes on here from an advertising channel, where nothing else is
            let mut ble = ble;
            if ble.is_none() && wifi.is_none() && wpan.is_none() && btc.is_none() && !classification.class.contains("wifi") {
                ble = elsewhere;
                if let Some(r) = &ble {
                    classify::confirm_ble(&mut classification, r);
                }
            }
            let announced = announcements[i].take();
            // television from a satellite or a radio amateur: one steady carrier on its own, which only its shape and its
            // symbol rate tell from others at first
            let steady_carrier = *w > 60e3 && f.envelope.duty > 0.9 && classify::by_features(classification.class);
            let dvbs = if steady_carrier && lte.is_empty() && nr.is_empty() && umts.is_empty() {
                let samples = crate::dvbs::Iq { len: iq.len(), fs, read: &|at, out| out.copy_from_slice(&iq[at..at + out.len()]) };
                crate::dvbs::report(&samples, *off, *w, DVBS_BITS)
            } else {
                None
            };
            if let Some(r) = &dvbs {
                classify::confirm_dvbs(&mut classification, r);
            }
            // analogue video, AM or FM, in a wide signal nothing else has named
            let wide = *w > 1.5e6 && dvbs.is_none() && fs >= 8e6 && lte.is_empty() && nr.is_empty() && umts.is_empty() && wifi.is_none() && dab.is_none() && v2x.is_none();
            // Outside the TV channels, a game console on a TV set's aerial lead for one, a sweep finds only the vision
            // carrier, and what is on it passes for speech: the lines tell
            let carrier = narrow(*w) && fs >= 2e6 && (40e6..900e6).contains(&hz) && unproven(classification.class);
            let video = if wide || carrier { crate::video::report(&iq, fs, *off, *w) } else { None };
            let nfm = nfm.filter(|_| video.is_none());
            let am = am.filter(|_| video.is_none());
            if let Some(r) = &video {
                classify::confirm_video(&mut classification, r);
            }
            classify::realistic(&mut classification, center_hz + off);
            // the frequency, measured in the capture and put on the service's raster
            let (freq_hz, channel_hz) = match classification.class {
                "fm_broadcast" | "fm_broadcast_mono" => {
                    let f0 = center_hz + off + f.fm.as_ref().map_or(0.0, |m| m.carrier_offset_hz as f64);
                    (Some(f0), snap(f0, 0.0, 50e3, 12e3))
                }
                "lte" => (lte.first().map(|c| c.freq_hz), lte.first().map(|c| c.freq_hz)),
                // as the radio's clock has it, and as it is
                "umts" if umts.len() == 1 => (Some(umts[0].freq_hz + umts[0].cfo_hz as f64), Some(umts[0].freq_hz)),
                "gps" => (Some(crate::gnss::L1_HZ), Some(crate::gnss::L1_HZ)),
                "beidou" => (Some(crate::gnss::B1I_HZ), Some(crate::gnss::B1I_HZ)),
                "glonass" => (Some(crate::gnss::G1_HZ), Some(crate::gnss::G1_HZ)),
                // the whole carrier's centre when the cell gave it, else its synchronisation block's
                "nr" => {
                    let best = nr.iter().max_by(|a, b| a.snr_db.total_cmp(&b.snr_db));
                    let f0 = best.map(|c| c.sib1.as_ref().and_then(|s| s.carrier.as_ref()).map_or(c.freq_hz, |k| k.center_hz));
                    (f0, f0)
                }
                "acars" => {
                    let f0 = acars.as_ref().and_then(|s| s.channels_hz.first().copied());
                    (f0, f0)
                }
                "hfdl" => {
                    let f0 = hfdl.as_ref().and_then(|s| s.channels_hz.first().copied());
                    (f0, f0)
                }
                "wpan" => {
                    let best = wpan.as_ref().and_then(|r| r.networks.iter().max_by_key(|n| n.packets));
                    (best.map(|n| center_hz + n.offset_hz), best.map(|n| crate::wpan::channel_hz(n.channel)))
                }
                "ble" => {
                    // an advertising channel before the others
                    let f0 = ble.as_ref().and_then(|r| r.channels.iter().find(|&&c| c >= 37).or(r.channels.first())).map(|&c| crate::ble::channel_hz(c));
                    (f0, f0)
                }
                "adsb" => (Some(1090e6), Some(1090e6)),
                "dab" | "ofdm_dab" if dab.is_some() => {
                    (dab.as_ref().map(|r| center_hz + r.freq_offset_hz), Some(center_hz))
                }
                "wifi" => {
                    let ch = wifi.as_ref().and_then(|r| r.networks.first()).and_then(|n| n.channel);
                    let f0 = match ch {
                        Some(c @ 1..=14) => Some(crate::wifi::channel_hz(c)),
                        Some(c) if (4900e6..7125e6).contains(&center_hz) => Some(5000e6 + 5e6 * c as f64),
                        _ => None,
                    };
                    (f0, f0)
                }
                "tetra" => {
                    let f0 = tetra.as_ref().map(|t| center_hz + t.offset_hz);
                    (f0, f0.and_then(|v| snap(v, 0.0, 6250.0, 2500.0)))
                }
                "dect" => {
                    let f0 = dect.as_ref().map(|d| center_hz + d.offset_hz);
                    (f0, f0.and_then(|v| snap(v, 1897.344e6, 1.728e6, 150e3)))
                }
                "gsm" => {
                    let f0 = gsm.as_ref().map(|r| center_hz + r.freq_offset_hz);
                    (f0, f0.and_then(|v| snap(v, 0.0, 200e3, 30e3)))
                }
                "vor" | "ils_loc" => {
                    let f0 = vor.as_ref().map(|r| center_hz + r.carrier_offset_hz);
                    (f0, f0.and_then(|v| snap(v, 0.0, 50e3, 3e3)))
                }
                "ils_gs" | "marker" | "ndb" => {
                    let f0 = vor.as_ref().map(|r| center_hz + r.carrier_offset_hz);
                    let (raster, off) = match classification.class {
                        "ndb" => (500.0, 150.0),
                        _ => (50e3, 8e3),
                    };
                    (f0, f0.and_then(|v| snap(v, 0.0, raster, off)))
                }
                "lora" => {
                    // channels sit on a 100 kHz raster (LoRaWAN) or 25 kHz (Meshtastic's slots), give or take the
                    // crystals' error
                    let best = lora.as_ref().and_then(|r| r.packets.iter().max_by_key(|p| (p.crc_ok == Some(true), p.header)));
                    let f0 = best.map(|p| center_hz + p.offset_hz);
                    // MeshCore's narrow channels follow no raster (869.618 MHz)
                    let raster = f0.filter(|_| best.is_some_and(|p| p.bw_hz >= 125e3));
                    (f0, raster.and_then(|v| snap(v, 0.0, 100e3, 15e3).or_else(|| snap(v, 0.0, 25e3, 6e3))))
                }
                "ais" => (ais_hz, ais_hz),
                "wmbus" => {
                    let f0 = meters.as_ref().map(|r| center_hz + r.telegrams[0].offset_hz);
                    // mode N's channel nearest the carrier, a crystal's error away at most
                    let n = f0.and_then(|v| crate::wmbus::N_CHANNELS.iter().map(|c| c.0).find(|c| (v - c).abs() < 4e3));
                    (f0, n.or(Some(crate::wmbus::CHANNEL_HZ)))
                }
                "dsc" => (Some(crate::dsc::CHANNEL_HZ), Some(crate::dsc::CHANNEL_HZ)),
                // the reference frequency, on a whole kHz as broadcasters announce it
                "drm" => {
                    let f0 = drm.as_ref().map(|r| center_hz + r.reference_offset_hz);
                    (f0, f0.and_then(|v| snap(v, 0.0, 1e3, 300.0)))
                }
                "packet" => (packet_at.map(|a| center_hz + a), None),
                "mpt1327" | "r09" => {
                    let f0 = mpt_at.map(|a| center_hz + a);
                    (f0, f0.and_then(|v| snap(v, 0.0, 6250.0, 1200.0)))
                }
                // channels of 10 or of 12.5 kHz
                "tetrapol" => {
                    let f0 = tetrapol.as_ref().map(|r| center_hz + r.freq_offset_hz);
                    (f0, f0.and_then(|v| snap(v, 0.0, 5e3, 600.0).or_else(|| snap(v, 0.0, 6250.0, 600.0))))
                }
                // the vision carrier, or the middle of an FM signal
                "analog_tv" | "fm_video" => (video.as_ref().map(|v| center_hz + v.carrier_offset_hz), None),
                "zwave" => {
                    let best = zwave.as_ref().and_then(|r| r.networks.iter().max_by(|a, b| a.snr_db.total_cmp(&b.snr_db)));
                    (best.map(|n| n.freq_hz), None)
                }
                "sigfox" => {
                    let best = sigfox.as_ref().and_then(|r| r.messages.iter().max_by(|a, b| a.snr_db.total_cmp(&b.snr_db)));
                    (best.map(|m| m.freq_hz), None)
                }
                // one of its channels, unless there are several in the target
                "elrs" => {
                    let on = |f: &&f64| (*f - center_hz - off).abs() < w / 2.0 + 100e3;
                    let channels: Vec<f64> = elrs.iter().flat_map(|r| &r.links).flat_map(|l| l.channels.iter().filter(on)).copied().collect();
                    let one = channels.first().copied().filter(|_| *w < 800e3).map(|f| channels.iter().copied().min_by(|a, b| (a - hz).abs().total_cmp(&(b - hz).abs())).unwrap_or(f));
                    (one, one)
                }
                "nbiot" => {
                    let f0 = nbiot.as_ref().map(|c| c.freq_hz);
                    (f0, f0)
                }
                "adsl" => {
                    let best = adsl.as_ref().and_then(|r| r.aircraft.iter().max_by(|a, b| a.snr_db.total_cmp(&b.snr_db)));
                    (best.map(|a| a.freq_hz), best.and_then(|a| [868.2e6, 868.4e6, 869.525e6].into_iter().find(|c| (a.freq_hz - c).abs() < 20e3)))
                }
                "pocsag" | "flex" => {
                    let f0 = pager_at.map(|a| center_hz + a);
                    (f0, f0.and_then(|v| snap(v, 0.0, 6250.0, 1500.0)))
                }
                "eot" => {
                    let f0 = eot_at.map(|a| center_hz + a);
                    (f0, f0.and_then(|v| snap(v, crate::eot::CHANNEL_HZ, 1e9, 5e3)))
                }
                "sarsat" => (sarsat.as_ref().and_then(|r| r.beacons.last()).map(|b| b.hz), None),
                "argos" => (argos.as_ref().and_then(|r| r.platforms.last()).map(|p| p.hz), None),
                "uat" => (Some(crate::uat::CHANNEL_HZ), Some(crate::uat::CHANNEL_HZ)),
                // the Doppler shift moves them by kHz during a pass: their channels only
                "meteor_lrpt" => (None, [137.1e6, 137.9e6].into_iter().find(|c| (hz - c).abs() < 40e3)),
                // they stand still, so the carrier is as true as the radio's clock
                "geosat" => (geosat.as_ref().map(|r| center_hz + r.offset_hz), None),
                "dvbs" | "dvbs2" => (dvbs.as_ref().map(|r| center_hz + r.offset_hz), None),
                "orbcomm" => {
                    let f0 = orbcomm_at.map_or(hz, |a| center_hz + a);
                    (None, crate::orbcomm::CHANNELS.into_iter().find(|c| (f0 - c).abs() < 8e3))
                }
                // analogue radio's channels lie on 6.25 kHz (or CB's 5 kHz)
                "fm_voice" => {
                    let f0 = nfm.as_ref().map(|r| center_hz + r.carrier_hz);
                    (f0, f0.and_then(|v| snap(v, 0.0, 6250.0, 1200.0).or_else(|| snap(v, 0.0, 5e3, 1000.0))))
                }
                "sstv" => {
                    let f0 = fm_at.map(|a| center_hz + a);
                    (f0, f0.and_then(|v| snap(v, 0.0, 6250.0, 1200.0).or_else(|| snap(v, 0.0, 5e3, 1000.0))))
                }
                "dme" | "tacan" => (None, Some((hz / 1e6).round() * 1e6)),
                "iridium" => (None, iridium.as_ref().filter(|r| r.frames > 0).map(|_| crate::iridium::CHANNEL_HZ)),
                "v2x" => (None, v2x.as_ref().map(|r| 5000e6 + 5e6 * r.channel as f64)),
                "am_voice" => {
                    let f0 = am_at.map(|a| center_hz + a);
                    (f0, f0.and_then(|v| snap(v, 0.0, 25e3 / 3.0, 1500.0)))
                }
                // nobody keeps to channels there: where the dial belongs
                "ssb_voice" => (ssb.as_ref().map(|r| center_hz + r.dial_hz), None),
                // a beacon may be some kilohertz off its channel
                "homing" => {
                    let f0 = am_at.map(|a| center_hz + a);
                    (f0, f0.and_then(|v| snap(v, 0.0, 25e3, 10e3)))
                }
                // broadcasters sit on whole kilohertz: 9 or 10 kHz apart on the medium waves, 5 on the short
                "am_broadcast" => {
                    let f0 = am_at.map(|a| center_hz + a);
                    (f0, f0.and_then(|v| snap(v, 0.0, 1e3, 300.0)))
                }
                _ => (None, None),
            };
            // where the features found a narrow signal, for one that no decoder placed; and its width, where that is
            // where it is shown
            let measured = f.centre_hz.map(|c| center_hz + off + c as f64);
            let freq_hz = if freq_hz.is_some() || channel_hz.is_some() { freq_hz } else { measured };
            let width_hz = measured
                .filter(|m| freq_hz.is_some_and(|f0| (f0 - m).abs() <= (f.width_hz as f64 / 2.0).max(2e3)))
                .map(|_| f.width_hz as f64);
            // a tone in FM is lines with gaps between, of which the features take the strongest
            let width_hz = sstv.as_ref().map(|r| r.width_hz).or(r09.as_ref().map(|r| r.width_hz)).or(dvbs.as_ref().map(|r| r.width_hz())).or(width_hz);
            let stands_db = steady.as_ref().filter(|_| narrow(*w)).and_then(|s| s.stands_db(*off, *w));
            // the modulation read blind gives way to a decoder's name
            if !classify::by_features(classification.class) {
                classification.evidence.retain(|e| e.key != "modulation");
            }
            out.push(Identified { key, features: f, classification, rds, lte, ble, adsb, tetra, dect, am, wifi, dab, dvbt2: None, dvbt: None, isdbt: None, atsc: None, atsc3: None, dtmb: None, vor, gsm, dmr, voice, sonde, vdl2, lora, meters, nr, umts, acars, hfdl, ais, wpan, zwave, sigfox, elrs, nbiot, btc, announced, adsl, pager, eot, sarsat, argos, uat, meteor, geosat, dvbs, orbcomm, nfm, sstv, dme, iridium, gnss, radar: None, v2x, dsc, mpt1327, r09, tetrapol, homing, packet, drm, cdr: None, hd: None, video, freq_hz, channel_hz, width_hz, stands_db });
        }
        // the pieces of a broadcast TV signal: its sidebands, colour and sound are nothing of their own
        let tv = out.iter().find(|o| o.classification.class == "analog_tv").and_then(|o| Some((o.video.clone()?, o.freq_hz, o.classification.clone())));
        if let Some((v, freq_hz, c)) = tv {
            let (lo, hi) = if v.console { (-6.75e6, 6.75e6) } else { (-1.25e6, 6.75e6) };
            for (o, off) in out.iter_mut().zip(offsets) {
                if o.video.is_none() && unproven(o.classification.class) && (lo..hi).contains(&(off - v.carrier_offset_hz)) {
                    *o = Identified { freq_hz, video: Some(v.clone()), ..Identified::new(std::mem::take(&mut o.key), o.features.clone(), c.clone()) };
                }
            }
        }
        beside_fm(&iq, fs, center_hz, offsets, widths, &mut out);
        hd_radio(&iq, fs, center_hz, offsets, widths, &mut out);
        // A camera's FM takes a dozen megahertz and has no edges, and its spectrum moves with the picture: a sweep makes
        // narrow pieces of it, and none is wide enough for its lines to show. So about the strongest piece that nobody
        // has named, all there is is looked at at once
        let beside = |o: &Identified, off: f64| unproven(o.classification.class) && classify::exists("fm_video", center_hz + off);
        let found = out.iter().find(|o| o.classification.class == "fm_video").and_then(|o| Some((o.video.clone()?, o.classification.clone())));
        let camera = found.or_else(|| {
            let strongest = out.iter().zip(offsets).filter(|&(o, off)| fs >= 4e6 && beside(o, *off)).max_by(|a, b| a.0.features.snr_db.total_cmp(&b.0.features.snr_db))?;
            let r = crate::video::report(&iq, fs, *strongest.1, 10e6).filter(|r| r.modulation == "fm")?;
            let mut c = classify::Classification { evidence: Vec::new(), ..strongest.0.classification.clone() };
            classify::confirm_video(&mut c, &r);
            Some((r, c))
        });
        if let Some((v, c)) = camera {
            for (o, off) in out.iter_mut().zip(offsets) {
                if o.video.is_none() && beside(o, *off) && (off - v.carrier_offset_hz).abs() < 7e6 {
                    *o = Identified { freq_hz: Some(center_hz + v.carrier_offset_hz), video: Some(v.clone()), ..Identified::new(std::mem::take(&mut o.key), o.features.clone(), c.clone()) };
                }
            }
        }
        out
    }

    /// A pulse capture (`PulseCapture`'s bytes) made at `fs` around `center_hz`: what each target's radar is.
    pub fn identify_pulses(&mut self, bytes: &[u8], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64], keys: Vec<String>) -> Result<JsValue, JsValue> {
        let cap = crate::radar::Capture::from_bytes(bytes).ok_or_else(|| JsValue::from_str("not a pulse capture"))?;
        let mut out = Vec::new();
        for ((off, w), key) in offsets.iter().zip(widths).zip(keys) {
            let f = features::Features { width_hz: *w as f32, ..Default::default() };
            let mut classification = classify::Classification { class: "unknown", family: "unknown", confidence: 0.2, evidence: Vec::new() };
            // the capture holds the band it was tuned to; a target outside it heard none of these pulses
            let radar = if off.abs() <= fs / 2.0 { crate::radar::report(&cap, center_hz + off) } else { None };
            if let Some(r) = &radar {
                classify::confirm_radar(&mut classification, r);
            } else if cap.pulses.len() >= 30 && !cap.overflow {
                classification.class = "tdma_bursts";
                classification.confidence = 0.4;
            }
            out.push(Identified { radar, ..Identified::new(key, f, classification) });
        }
        out.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The messages to everybody that the LTE carrier `offset_hz` from the centre sends in this capture, long enough
    /// for them to come round (lte_warnings.rs): their pages.
    pub fn lte_warnings(&mut self, cs8: &[u8], fs: f64, offset_hz: f64, key: String) -> Result<JsValue, JsValue> {
        let pages = self.warnings.entry(key).or_default().read(cs8, fs, offset_hz);
        pages.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// `seconds` of the transport stream that the radio's own DVB-T demodulator gave on the channel `width_hz` wide about
    /// `center_hz`, and the TPS it read (`dvbt::Tps`): the multiplex, for each target on it.
    #[allow(clippy::too_many_arguments)]
    pub fn identify_packets(&self, stream: &[u8], tps: &[u8], seconds: f64, center_hz: f64, width_hz: f64, widths: &[f64], keys: Vec<String>) -> Result<JsValue, JsValue> {
        let tps = crate::dvbt::Tps::from_bytes(tps).ok_or_else(|| JsValue::from_str("not the TPS"))?;
        let dvbt = crate::dvbt::demodulated(&tps, (width_hz / 1e6) as f32, stream, seconds as f32);
        let mut out = Vec::new();
        for (w, key) in widths.iter().zip(keys) {
            let f = features::Features { width_hz: *w as f32, ..Default::default() };
            let mut classification = classify::Classification { class: "unknown", family: "unknown", confidence: 0.2, evidence: Vec::new() };
            if let Some(r) = &dvbt {
                classify::confirm_dvbt(&mut classification, r);
            }
            out.push(Identified { channel_hz: dvbt.is_some().then_some(center_hz), dvbt: dvbt.clone(), ..Identified::new(key, f, classification) });
        }
        out.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn forget(&mut self, key: &str) {
        self.rds.remove(key);
        self.warnings.remove(key);
    }
}

/// For native code, which has no JsValue (examples/recordings.rs).
impl Identifier {
    /// What `identify` says of each target, for serde to write.
    pub fn recognise(&mut self, cs8: &[u8], fs: f64, center_hz: f64, offsets: &[f64], widths: &[f64], keys: Vec<String>) -> Vec<impl Serialize + use<>> {
        self.identified(cs8, fs, center_hz, offsets, widths, keys)
    }
}

impl Default for Identifier {
    fn default() -> Self {
        Self::new()
    }
}

/// Listening to a broadcast FM station: cs8 in, stereo audio out, RDS from the last few seconds on request.
#[wasm_bindgen]
pub struct FmListener {
    demod: fm::FmDemod,
    audio: fm::StereoAudio,
    mpx: Vec<f32>,
    keep: usize,
    disc: Vec<f32>,
    same: SameEar,
}

#[wasm_bindgen]
impl FmListener {
    /// `offset_hz`: station minus the tuned frequency; `deemphasis_us`: 50 (most of the world) or 75 (Americas).
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64, deemphasis_us: f64) -> Self {
        let demod = fm::FmDemod::new(fs, offset_hz);
        let audio = fm::StereoAudio::new(demod.fs1, deemphasis_us);
        let keep = (demod.fs_mpx * 4.0) as usize;
        let same = SameEar::new(audio.fs);
        Self { demod, audio, mpx: Vec::new(), keep, disc: Vec::new(), same }
    }

    pub fn audio_rate(&self) -> f64 {
        self.audio.fs
    }

    /// Whether the channels differ now: the station sends a stereo pilot, and strong enough.
    pub fn stereo(&self) -> bool {
        self.audio.stereo()
    }

    /// Raw HackRF bytes in, audio samples out, left and right in turns. The MPX for RDS piles up until `take_mpx`.
    pub fn push(&mut self, cs8: &[u8]) -> Vec<f32> {
        let iq = cs8_to_complex(cs8);
        self.disc.clear();
        self.demod.process(&iq, &mut self.disc, &mut self.mpx);
        if self.mpx.len() > self.keep {
            // nobody is taking it: keep only the newest seconds
            self.mpx.drain(..self.mpx.len() - self.keep);
        }
        let mut out = Vec::new();
        self.audio.process(&self.disc, &mut out);
        let mono: Vec<f32> = out.chunks_exact(2).map(|v| (v[0] + v[1]) / 2.0).collect();
        self.same.hear(&mono);
        out
    }

    /// The headers of warnings heard since the last call (`same::Alert`), undefined for none.
    pub fn take_alerts(&mut self) -> Result<JsValue, JsValue> {
        self.same.take()
    }

    /// The MPX demodulated since the last call, for RDS decoding elsewhere: decoding a few seconds takes long
    /// enough to starve the audio and the USB transfers if it ran on the listening thread.
    pub fn take_mpx(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.mpx)
    }

    pub fn mpx_rate(&self) -> f64 {
        self.demod.fs_mpx
    }

    /// Mean power of the selected channel, dB (signal strength).
    pub fn power_db(&self) -> f64 {
        10.0 * self.demod.power().max(1e-30).log10()
    }
}

/// Synthetic broadcast FM stations with RDS (for the app's demo mode): one per offset, the name picked by `ids`
/// so the same station keeps its name across captures.
#[wasm_bindgen]
pub fn synth_fm(fs: f64, seconds: f64, offsets: &[f64], ids: &[u32], seed: u32) -> Vec<u8> {
    const NAMES: [(&str, &str, u16, u8); 6] = [
        ("RADIO 1 ", "News every hour, on the hour", 0x3201, 1),
        ("POP FM  ", "Now playing: The Test Signals - Demo", 0x3202, 10),
        ("ROCK 99 ", "Rock until midnight", 0x3203, 11),
        ("CLASSIC ", "Chopin - Nocturne in E flat, Op. 9", 0x3204, 14),
        ("CITY FM ", "Slow traffic on the ring road", 0x3205, 3),
        ("JAZZ FM ", "Jazz for a good night", 0x3206, 24),
    ];
    let stations: Vec<crate::rds_synth::SynthStation> = offsets
        .iter()
        .zip(ids)
        .map(|(&o, &id)| {
            let (ps, rt, pi, pty) = NAMES[id as usize % NAMES.len()];
            // RT+ marks the artist (4) and title (1) where the text names them; the first station's broadcaster
            // has two more programmes (EON), and the city's own station traffic messages
            let tags = match pi {
                0x3202 => vec![(4, 13, 16), (1, 32, 4)],
                0x3204 => vec![(4, 0, 6), (1, 9, 25)],
                _ => Vec::new(),
            };
            let others = if pi == 0x3201 { vec![(0x3211, "RADIO 2 ".into()), (0x3221, "RADIO 3 ".into())] } else { Vec::new() };
            let traffic = if pi == 0x3205 { vec![(108, 1201), (108, 1202), (701, 1203), (401, 1204), (201, 1205)] } else { Vec::new() };
            crate::rds_synth::SynthStation { offset_hz: o, pi, ps: ps.into(), rt: rt.into(), pty, level: 0.25, tags, others, traffic }
        })
        .collect();
    crate::rds_synth::synth_cs8(fs, seconds, &stations, 0.03, seed as u64)
}

/// Follows aircraft in a continuous 2 MS/s cs8 stream (Mode S / ADS-B).
#[wasm_bindgen]
pub struct AdsbTracker {
    demod: crate::adsb::Demodulator,
    tracker: crate::adsb::Tracker,
    samples: u64,
}

impl Default for AdsbTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl AdsbTracker {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self { demod: crate::adsb::Demodulator::new(), tracker: crate::adsb::Tracker::new(), samples: 0 }
    }

    /// New samples; returns how many frames with a good CRC they held.
    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        let iq = cs8_to_complex(cs8);
        self.samples += iq.len() as u64;
        let (f, ap) = self.demod.push(&iq);
        self.tracker.add(&f, &ap, crate::adsb::FS);
        f.len() as u32
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / crate::adsb::FS
    }

    pub fn frames(&self) -> f64 {
        self.tracker.frames as f64
    }

    /// Aircraft heard in the last `max_age_s`; ones silent for five minutes are forgotten.
    pub fn aircraft(&mut self, max_age_s: f64) -> Result<JsValue, JsValue> {
        let now = self.seconds();
        self.tracker.forget_older(now, 300.0);
        self.tracker
            .aircraft(now, max_age_s)
            .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's aircraft around (lat, lon) as a cs8 capture at `fs`, `offset_hz` from its centre, `t0` seconds into
/// their flight.
#[wasm_bindgen]
pub fn synth_adsb(fs: f64, offset_hz: f64, t0: f64, seconds: f64, lat: f64, lon: f64, seed: u32) -> Vec<u8> {
    crate::adsb::synth_capture(&crate::adsb::demo_fleet(lat, lon), t0, seconds, fs, offset_hz, seed as u64)
}

/// The demo's TETRA cell as a cs8 capture at `fs`, its main carrier `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_tetra(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::tetra::synth_capture(&crate::tetra::demo_cell(), seconds, fs, offset_hz, seed as u64)
}

/// The demo's DECT base as a cs8 capture at `fs`, its carrier `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_dect(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::dect::synth_capture(&crate::dect::demo_base(), seconds, fs, offset_hz, seed as u64)
}

/// Plays a narrow channel by hand: NFM, AM, USB, LSB or CW (`mode`), `bandwidth_hz` wide; audio at ~24 kHz out.
/// The squelch: "off", "auto" (channel over the band beside it) or "level" (`level_db` full scale).
#[wasm_bindgen]
pub struct NarrowListener {
    rx: crate::receiver::Receiver,
    same: SameEar,
    /// In FM: who spoke, on Europe's inland waterways.
    atis: Option<crate::atis::Decoder>,
    signed: Vec<String>,
    /// In FM: selective calls, the last one.
    selcall: Option<crate::selcall::Listener>,
    called: Option<crate::selcall::Call>,
    /// In FM: buses and trams that ask the traffic lights for green.
    transport: Option<crate::r09::Listener>,
    telegrams: Vec<crate::r09::Telegram>,
    /// In AM: the time code of WWV and WWVH.
    wwv: Option<crate::wwv::Decoder>,
    time: Option<crate::wwv::Reading>,
    /// In SSB and CW: radioteletype, Morse and more. In AM: the texts and pictures of broadcasts.
    writer: Option<crate::written::Writer>,
}

/// Listens for the data before a warning (SAME) in what is being listened to.
struct SameEar {
    decoder: crate::same::Decoder,
    alerts: Vec<crate::same::Alert>,
}

impl SameEar {
    fn new(fs: f64) -> Self {
        Self { decoder: crate::same::Decoder::new(fs), alerts: Vec::new() }
    }

    fn hear(&mut self, sound: &[f32]) {
        self.alerts.extend(self.decoder.push(sound));
    }

    fn take(&mut self) -> Result<JsValue, JsValue> {
        if self.alerts.is_empty() {
            return Ok(JsValue::UNDEFINED);
        }
        let all = std::mem::take(&mut self.alerts);
        all.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

fn squelch_of(kind: &str, level_db: f32) -> crate::receiver::Squelch {
    use crate::receiver::Squelch;
    match kind {
        "auto" => Squelch::Auto,
        "level" => Squelch::Level(level_db),
        _ => Squelch::Off,
    }
}

#[wasm_bindgen]
impl NarrowListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64, mode: &str, bandwidth_hz: f64, squelch: &str, level_db: f32) -> Result<NarrowListener, JsError> {
        let m = crate::receiver::Mode::parse(mode).ok_or_else(|| JsError::new("unknown mode"))?;
        let rx = crate::receiver::Receiver::new(fs, offset_hz, m, bandwidth_hz, squelch_of(squelch, level_db));
        let same = SameEar::new(rx.audio_rate);
        let atis = (m == crate::receiver::Mode::Nfm).then(|| crate::atis::Decoder::new(rx.audio_rate));
        let selcall = (m == crate::receiver::Mode::Nfm).then(|| crate::selcall::Listener::new(rx.audio_rate));
        let transport = (m == crate::receiver::Mode::Nfm).then(|| crate::r09::Listener::new(rx.if_rate));
        let wwv = (m == crate::receiver::Mode::Am).then(|| crate::wwv::Decoder::new(rx.audio_rate));
        let writer = match m {
            crate::receiver::Mode::Usb | crate::receiver::Mode::Lsb | crate::receiver::Mode::Cw => Some(crate::written::Writer::new(rx.audio_rate)),
            crate::receiver::Mode::Am => Some(crate::written::Writer::of_a_broadcast(rx.audio_rate)),
            _ => None,
        };
        Ok(Self { rx, same, atis, signed: Vec::new(), selcall, called: None, transport, telegrams: Vec::new(), wwv, time: None, writer })
    }

    pub fn audio_rate(&self) -> f64 {
        self.rx.audio_rate
    }

    pub fn push(&mut self, cs8: &[u8]) -> Vec<f32> {
        let sound = self.rx.process(&cs8_to_complex(cs8));
        self.same.hear(&sound);
        if let Some(d) = &mut self.atis {
            self.signed.extend(d.push(&sound).into_iter().map(|s| s.id));
        }
        if let Some(d) = &mut self.selcall {
            self.called = d.push(&sound).pop().or(self.called.take());
        }
        if let Some(d) = &mut self.transport {
            self.telegrams.extend(d.push(self.rx.if_samples()));
        }
        if let Some(d) = &mut self.wwv {
            self.time = d.push(&sound).or(self.time.take());
        }
        if let Some(d) = &mut self.writer {
            d.push(&sound);
        }
        sound
    }

    /// The texts (`written::Text`) that have ended since the last call, and with `coming` those that are coming in; undefined
    /// for none.
    pub fn take_texts(&mut self, coming: bool) -> Result<JsValue, JsValue> {
        let texts = self.writer.as_mut().map(|d| d.take(coming)).unwrap_or_default();
        if texts.is_empty() {
            return Ok(JsValue::UNDEFINED);
        }
        texts.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The pictures that came between the letters (`mfsk::Picture`), the last few, undefined for none.
    pub fn pictures(&self) -> Result<JsValue, JsValue> {
        let pictures = self.writer.as_ref().map(|d| d.pictures()).unwrap_or_default();
        if pictures.is_empty() {
            return Ok(JsValue::UNDEFINED);
        }
        pictures.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// What has come of one of them, RGBA, `width` pixels wide.
    pub fn picture(&self, id: u32) -> Vec<u8> {
        self.writer.as_ref().and_then(|d| d.picture(id)).unwrap_or_default()
    }

    /// The time that a station gave since the last call (`wwv::Reading`), undefined for none.
    pub fn take_time(&mut self) -> Result<JsValue, JsValue> {
        let Some(t) = self.time.take() else { return Ok(JsValue::UNDEFINED) };
        t.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The signatures of ships (`atis::Signature`) heard since the last call.
    pub fn take_signed(&mut self) -> Vec<String> {
        std::mem::take(&mut self.signed)
    }

    /// The last selective call since the last call of this (`selcall::Call`), undefined for none.
    pub fn take_called(&mut self) -> Result<JsValue, JsValue> {
        let Some(c) = self.called.take() else { return Ok(JsValue::UNDEFINED) };
        c.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The telegrams of buses and trams since the last call (`r09::Telegram`), undefined for none.
    pub fn take_telegrams(&mut self) -> Result<JsValue, JsValue> {
        if self.telegrams.is_empty() {
            return Ok(JsValue::UNDEFINED);
        }
        std::mem::take(&mut self.telegrams).serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The headers of warnings heard since the last call (`same::Alert`), undefined for none.
    pub fn take_alerts(&mut self) -> Result<JsValue, JsValue> {
        self.same.take()
    }

    /// The listening is over: the texts that are coming in end here.
    pub fn end(&mut self) {
        if let Some(d) = &mut self.writer {
            d.end();
        }
    }

    pub fn set_squelch(&mut self, squelch: &str, level_db: f32) {
        self.rx.set_squelch(squelch_of(squelch, level_db));
    }

    /// Channel power, dB full scale.
    pub fn power_db(&self) -> f32 {
        self.rx.power_db()
    }

    pub fn is_open(&self) -> bool {
        self.rx.is_open()
    }
}

/// A ship that says something for a second in FM and signs it (ATIS), as cs8; `id` has ten digits.
#[wasm_bindgen]
pub fn synth_signed(fs: f64, offset_hz: f64, id: &str) -> Vec<u8> {
    to_cs8(&crate::atis::spoken(fs, offset_hz, id))
}

/// WWV or WWVH (`id`) from `unix_s` on, as cs8.
#[wasm_bindgen]
pub struct WwvTransmitter {
    inner: crate::wwv::Transmitter,
}

#[wasm_bindgen]
impl WwvTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(id: &str, fs: f64, offset_hz: f64, unix_s: f64) -> WwvTransmitter {
        WwvTransmitter { inner: crate::wwv::Transmitter::new(id, fs, offset_hz, unix_s as i64) }
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        to_cs8(&self.inner.next(samples))
    }
}

/// A station that sends `text` as radioteletype again and again, as cs8: its two tones around `offset_hz`.
#[wasm_bindgen]
pub struct RttyTransmitter {
    inner: crate::rtty::Sender,
}

#[wasm_bindgen]
impl RttyTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(text: &str, baud: f64, shift_hz: f64, fs: f64, offset_hz: f64) -> RttyTransmitter {
        RttyTransmitter { inner: crate::rtty::Sender::new(text, baud, offset_hz + shift_hz / 2.0, offset_hz - shift_hz / 2.0, fs) }
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        let x: Vec<Complex32> = self.inner.next(samples).iter().map(|&p| Complex32::from_polar(0.3, p as f32)).collect();
        to_cs8(&x)
    }
}

/// A machine that sends `text` in Morse again and again, as cs8: `words` a minute, its tone `offset_hz` from the centre.
#[wasm_bindgen]
pub struct MorseTransmitter {
    inner: crate::morse::Sender,
    /// The tone's phase, and how far it goes in a sample.
    phase: f64,
    step: f64,
}

#[wasm_bindgen]
impl MorseTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(text: &str, words: f64, fs: f64, offset_hz: f64) -> MorseTransmitter {
        MorseTransmitter { inner: crate::morse::Sender::new(text, words, fs, 0.0, || 0.0), phase: 0.0, step: std::f64::consts::TAU * offset_hz / fs }
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        let x: Vec<Complex32> = self
            .inner
            .next(samples)
            .iter()
            .map(|&v| {
                self.phase = (self.phase + self.step) % std::f64::consts::TAU;
                Complex32::from_polar(0.3 * v, self.phase as f32)
            })
            .collect();
        to_cs8(&x)
    }
}

/// One who types in PSK31, for `PskTransmitter`.
struct Typist {
    sender: crate::psk31::Sender,
    /// How strong the tone is now and at the next step of the sender, and how far it is between them.
    strength: [f32; 2],
    part: f64,
    phase: Complex64,
    turn: Complex64,
}

/// People who type in PSK31 (or, at 62.5 Bd, in PSK63), each `texts` of theirs again and again and `offsets_hz` from the
/// centre, as cs8.
#[wasm_bindgen]
pub struct PskTransmitter {
    typists: Vec<Typist>,
    /// Steps of the senders in a sample.
    step: f64,
}

#[wasm_bindgen]
impl PskTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(texts: Vec<String>, baud: f64, fs: f64, offsets_hz: &[f64]) -> PskTransmitter {
        // a line between so many steps of a symbol is as good as the curve
        let rate = 64.0 * baud;
        let one = |(text, hz): (&String, &f64)| {
            let mut sender = crate::psk31::Sender::new(text, baud, rate);
            let first = sender.next(2);
            let turn = Complex64::from_polar(1.0, std::f64::consts::TAU * hz / fs);
            Typist { sender, strength: [first[0], first[1]], part: 0.0, phase: Complex64::new(1.0, 0.0), turn }
        };
        PskTransmitter { typists: texts.iter().zip(offsets_hz).map(one).collect(), step: rate / fs }
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        let mut x = vec![Complex32::default(); samples];
        let loud = 0.5 / self.typists.len().max(1) as f32;
        for t in &mut self.typists {
            for v in &mut x {
                t.phase *= t.turn;
                t.part += self.step;
                if t.part >= 1.0 {
                    t.part -= 1.0;
                    t.strength = [t.strength[1], t.sender.next(1)[0]];
                }
                let strength = loud * (t.strength[0] + (t.strength[1] - t.strength[0]) * t.part as f32);
                *v += Complex32::new(t.phase.re as f32, t.phase.im as f32) * strength;
            }
            t.phase /= t.phase.norm();
        }
        to_cs8(&x)
    }
}

/// Stations that call each other by themselves (ALE), each of `lines` a transmission (`crate::ale::Sender`), again and again,
/// as cs8: the dial of the upper sideband is `offset_hz` from the centre.
#[wasm_bindgen]
pub struct AleTransmitter {
    inner: crate::ale::Sender,
    offset_hz: f64,
}

#[wasm_bindgen]
impl AleTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(lines: Vec<String>, pause_s: f64, fs: f64, offset_hz: f64) -> AleTransmitter {
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        AleTransmitter { inner: crate::ale::Sender::new(&lines, 6, pause_s, fs), offset_hz }
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        let tones = self.inner.next(samples, self.offset_hz);
        let x: Vec<Complex32> = tones.iter().map(|p| p.map_or(Complex32::default(), |p| Complex32::from_polar(0.3, p as f32))).collect();
        to_cs8(&x)
    }
}

/// A broadcast in AM that sends `texts` in MFSK32, and a picture with the first of them, again and again, as cs8: its
/// carrier is `offset_hz` from the centre.
#[wasm_bindgen]
pub struct RadiogramTransmitter {
    inner: crate::mfsk::Sender,
    /// The angle of the carrier, and how far it goes in a sample.
    phase: f64,
    step: f64,
}

#[wasm_bindgen]
impl RadiogramTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(texts: Vec<String>, fs: f64, offset_hz: f64) -> RadiogramTransmitter {
        let mode = &crate::mfsk::MODES[1];
        let (width, height) = (120, 90);
        let mut inner = crate::mfsk::Sender::new(1_500.0, fs).pause(1.0);
        for (i, text) in texts.iter().enumerate() {
            inner = if i == 0 { inner.show(mode, text, (width, height), &crate::sstv::view(width, height), 8) } else { inner.say(mode, text) };
        }
        RadiogramTransmitter { inner, phase: 0.0, step: std::f64::consts::TAU * offset_hz / fs }
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        let sound = self.inner.next(samples);
        let x: Vec<Complex32> = sound
            .iter()
            .map(|p| {
                self.phase = (self.phase + self.step) % std::f64::consts::TAU;
                Complex32::from_polar(0.3 + 0.2 * p.map_or(0.0, |p| p.sin() as f32), self.phase as f32)
            })
            .collect();
        to_cs8(&x)
    }
}

/// Listening to every channel of the airband at once (radio/air-chain.ts).
#[wasm_bindgen]
pub struct AirbandListener {
    inner: crate::airband::Airband,
}

#[wasm_bindgen]
impl AirbandListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64, lo_hz: f64, hi_hz: f64) -> Self {
        Self { inner: crate::airband::Airband::new(fs, center_hz, lo_hz, hi_hz) }
    }

    pub fn audio_rate(&self) -> f64 {
        crate::airband::AUDIO_RATE
    }

    pub fn push(&mut self, cs8: &[u8]) -> Vec<f32> {
        self.inner.push(cs8)
    }

    pub fn skip(&mut self, hz: &[f64]) {
        self.inner.skip(hz);
    }

    pub fn playing(&self) -> Option<f64> {
        self.inner.playing()
    }

    pub fn is_open(&self) -> bool {
        self.inner.is_open()
    }

    pub fn power_db(&self) -> Option<f32> {
        self.inner.power_db()
    }

    pub fn take_heard(&mut self) -> Result<JsValue, JsValue> {
        self.inner.take_heard().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's airband: a tower and a crew, an approach on another channel, a weather broadcast that never stops, and
/// ACARS.
#[wasm_bindgen]
pub struct AirbandDemo {
    band: crate::airband::synth::Band,
}

#[wasm_bindgen]
impl AirbandDemo {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { band: crate::airband::synth::demo(fs, center_hz) }
    }

    /// The next `n` samples, cs8.
    pub fn next(&mut self, n: usize) -> Vec<u8> {
        self.band.next(n)
    }
}

/// A synthetic keyed AM voice channel as a cs8 capture at `fs`, `offset_hz` from the centre (the demo).
#[wasm_bindgen]
pub fn synth_am(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::am::synth_capture(fs, offset_hz, seconds, 2.5, 2.0, 3.0, seed as u64)
}

/// A radio amateur talking in single sideband at `fs`, the dial `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_ssb(fs: f64, offset_hz: f64, lower: bool, seconds: f64, seed: u32) -> Vec<u8> {
    crate::ssb::synth(fs, offset_hz, lower, seconds, 3.0, seed as u64)
}

/// The demo's FPV camera: colour video in FM (PAL, 625 lines) with its sound at 6.5 MHz, `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_fm_video(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    to_cs8(&crate::video::synth::fm(fs, offset_hz, seconds, 625, true, 6.5, 3e6, 20e-6, 0.03, seed as u64))
}

/// A made-up AM broadcaster: a carrier that never stops, with music on it (`music`) or speech.
#[wasm_bindgen]
pub fn synth_am_station(fs: f64, offset_hz: f64, seconds: f64, music: bool, seed: u32) -> Vec<u8> {
    crate::am::synth_station(fs, offset_hz, seconds, music, 3.0, seed as u64)
}

/// The demo's DRM station as a cs8 capture at `fs`, its reference frequency `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_drm(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::drm::synth_capture(fs, offset_hz, seconds, seed as u64)
}

/// The demo's access points (802.11b beacons) on 2.4 GHz `channel` as a cs8 capture at 20 MS/s, the channel
/// `offset_hz` from the centre, `t0` seconds into their schedule; on channel 6 also a drone near `lat`, `lon`.
#[wasm_bindgen]
pub fn synth_wifi(channel: u8, offset_hz: f64, t0: f64, seconds: f64, lat: f64, lon: f64, seed: u32) -> Vec<u8> {
    let mut aps = if channel == 6 { crate::wifi::demo_aps(channel) } else { crate::wifi::demo_cafe(channel) };
    if channel == 6 {
        aps.push(crate::wifi::demo_drone(channel, lat, lon));
    }
    crate::wifi::synth_capture(&aps, crate::wifi::FS, offset_hz, t0, seconds, seed as u64)
}

/// A DVB-T2 multiplex on `channel_hz` (T2-SISO, 32K, made-up network, system and cell IDs) as a cs8 capture at
/// 64/7 MS/s, `offset_hz` from the centre, `t0` seconds in (the demo). `variant` 1 is a second, more robust
/// multiplex: guard interval 19/256, 64-QAM at 3/5 and 16-QAM at 1/2 in two PLPs. Each PLP carries a made-up
/// transport stream with service names.
#[wasm_bindgen]
pub fn synth_dvbt2(channel_hz: f64, variant: u8, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let (mut pre, mut post) = crate::dvbt2::example_l1(channel_hz as u32);
    if variant == 1 {
        (pre.s2, pre.guard, pre.num_data_symbols, pre.cell_id) = (0b1110, 6, 60, 0x0A02);
        post.plps[0].modulation = 2;
        post.plps[0].cod = 1;
        (post.plps[0].blocks, post.plps[0].blocks_max) = (110, 110);
        let mut second = post.plps[0].clone();
        // the second PLP's cells follow the first one's 110 blocks of 10 800
        (second.id, second.blocks, second.blocks_max, second.modulation, second.cod, second.start) = (1, 24, 24, 1, 0, 110 * 10_800);
        post.plps.push(second);
        crate::dvbt2::fill_sizes(&mut pre, &post);
    }
    crate::dvbt2::synth_multiplex(&pre, &post, crate::dvbt2::FS_8MHZ, offset_hz, 3_500.0, t0, seconds, seed as u64)
}

/// A DVB-T multiplex (8K, 64-QAM, rate 2/3, guard 1/4, a made-up cell ID) as a cs8 capture at 64/7 MS/s,
/// `offset_hz` from the centre, with a few kilohertz of tuning error and a receiver clock 8 ppm fast (the demo).
#[wasm_bindgen]
pub fn synth_dvbt(offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let p = crate::dvbt::synth::Params { mode: 1, constellation: 2, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 3, cell_id: Some(0x0E21) };
    let fs = 64e6 / 7.0;
    let x = crate::dvbt::synth::signal(&p, 8.0, seconds + 0.01, seed as u64);
    let y = crate::dvbt::synth::received(&x, fs, offset_hz + 2_900.0, 8.0, 0.04, seed as u64);
    to_cs8(&y.iter().map(|v| v * 0.18).collect::<Vec<_>>())
}

/// The demo's television repeater of radio amateurs (DVB-S2, QPSK 3/4, 1 MBd) as a cs8 capture at `fs`, `offset_hz` from the
/// centre.
#[wasm_bindgen]
pub fn synth_dvbs(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::dvbs::synth::Demo::new(fs, offset_hz, Vec::new(), Vec::new(), seed as u64).next((fs * seconds) as usize)
}

/// The demo's ATSC 3.0 station on `freq_hz` as a cs8 capture at `fs` centred on `center_hz`, by a radio whose clock is
/// `slow_ppm` slow, `t0` seconds in.
#[wasm_bindgen]
pub fn synth_atsc3(fs: f64, center_hz: f64, freq_hz: f64, slow_ppm: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let x = crate::atsc3::synth::DEMO.received(fs, center_hz, freq_hz - center_hz, slow_ppm, t0, seconds, 0.03, seed as u64);
    to_cs8(&x.iter().map(|v| v * 0.18).collect::<Vec<_>>())
}

/// The demo's DAB ensembles (`which` 0 or 1) as a 2.048 MS/s cs8 capture, `offset_hz` from the centre, with a
/// few kilohertz of tuning error, `t0` seconds in.
#[wasm_bindgen]
pub fn synth_dab(which: u8, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let e = if which == 0 { crate::dab::demo_ensemble() } else { crate::dab::demo_second() };
    crate::dab::synth_capture(&e, offset_hz, 2_700.0, t0, seconds, seed as u64)
}

/// Listening to a DAB ensemble: the FIC all the time, one station's audio as encoded frames for WebCodecs
/// (DAB+ AUs or MPEG Layer II frames).
#[wasm_bindgen]
pub struct DabListener {
    rx: crate::dab_audio::Receiver,
    lengths: Vec<u32>,
    slides: std::collections::VecDeque<crate::mot::Slide>,
}

/// A picture that a DAB station sent.
#[wasm_bindgen]
pub struct DabSlide(crate::mot::Slide);

#[wasm_bindgen]
impl DabSlide {
    /// The file: JPEG or PNG, as `mime` says.
    pub fn image(&self) -> Vec<u8> {
        self.0.image.clone()
    }

    pub fn mime(&self) -> String {
        self.0.mime.into()
    }

    /// When to show it, seconds since 1970; 0: at once.
    pub fn at(&self) -> f64 {
        match self.0.trigger {
            crate::mot::Trigger::Now => 0.0,
            crate::mot::Trigger::At(t) => t,
        }
    }
}

#[wasm_bindgen]
impl DabListener {
    /// `fs`: 2.048 MS/s; `offset_hz`: the ensemble's centre minus the tuned frequency.
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { rx: crate::dab_audio::Receiver::new(fs, offset_hz), lengths: Vec::new(), slides: Default::default() }
    }

    /// The station to play by SId (hex), or none.
    pub fn select(&mut self, sid: Option<String>) {
        self.rx.select(sid.as_deref());
        self.slides.clear();
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.rx.push(&cs8_to_complex(cs8));
    }

    /// The frames decoded since the last call, end to end; `frame_lengths` tells them apart (0: one lost, to be
    /// played as silence).
    pub fn take_frames(&mut self) -> Vec<u8> {
        let frames = self.rx.take_frames();
        self.lengths = frames.iter().map(|f| f.len() as u32).collect();
        frames.concat()
    }

    pub fn frame_lengths(&self) -> Vec<u32> {
        self.lengths.clone()
    }

    /// The next picture that the station sent, one a call; none: there is none yet.
    pub fn take_slide(&mut self) -> Option<DabSlide> {
        self.slides.extend(self.rx.take_slides());
        self.slides.pop_front().map(DabSlide)
    }

    /// `dab_audio::Status`: the ensemble, its stations, what is playing and how well.
    pub fn status(&self) -> Result<JsValue, JsValue> {
        self.rx.status().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's DAB ensemble (`which` 0 or 1) as an endless 2.048 MS/s cs8 stream with its stations playing the
/// demo clips (`aac`: AUs each after a u16 length; `mp2`: 96 kb/s Layer II frames) and sending `image` (a PNG or JPEG
/// file), `offset_hz` from the centre.
#[wasm_bindgen]
pub struct DabDemo(crate::dab_audio::DemoStream);

#[wasm_bindgen]
impl DabDemo {
    #[wasm_bindgen(constructor)]
    pub fn new(which: u8, offset_hz: f64, aac: &[u8], mp2: &[u8], image: &[u8], seed: u32) -> Self {
        let e = if which == 0 { crate::dab::demo_ensemble() } else { crate::dab::demo_second() };
        Self(crate::dab_audio::DemoStream::new(&e, offset_hz, 2_700.0, aac, mp2, image, seed as u64))
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        self.0.next(samples)
    }
}

// ---------- listening to DRM ----------

/// Plays a service of a DRM station: the encoded audio frames for the browser's decoder, its text, how well it comes in.
#[wasm_bindgen]
pub struct DrmListener {
    rx: crate::drm_live::Receiver,
    lengths: Vec<u32>,
}

#[wasm_bindgen]
impl DrmListener {
    /// `offset_hz`: the station's reference frequency minus the tuned one.
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { rx: crate::drm_live::Receiver::new(fs, offset_hz), lengths: Vec::new() }
    }

    /// The service to play by its identifier, or none.
    pub fn select(&mut self, id: Option<u32>) {
        self.rx.select(id);
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.rx.push(&cs8_to_complex(cs8));
    }

    /// The frames decoded since the last call, end to end; `frame_lengths` tells them apart (0: one lost, to be
    /// played as silence).
    pub fn take_frames(&mut self) -> Vec<u8> {
        let frames = self.rx.take_frames();
        self.lengths = frames.iter().map(|f| f.len() as u32).collect();
        frames.concat()
    }

    pub fn frame_lengths(&self) -> Vec<u32> {
        self.lengths.clone()
    }

    /// `drm_live::Status`: the station, its services, what is playing and how well.
    pub fn status(&self) -> Result<JsValue, JsValue> {
        self.rx.status().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's DRM station as an endless cs8 stream at `fs`, playing `aac` (AUs each after a u16 length) and saying `text`.
#[wasm_bindgen]
pub struct DrmDemo(crate::drm_live::DemoStream);

#[wasm_bindgen]
impl DrmDemo {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64, aac: &[u8], text: &str, seed: u32) -> Self {
        let stream = crate::drm_aac::stream(&crate::drm_aac::clip_frames(aac), 850, 0, text);
        Self(crate::drm_live::DemoStream::new(crate::drm::demo(stream), fs, offset_hz, seed as u64))
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        self.0.next(samples)
    }
}

// ---------- watching a DVB-T2 programme live ----------

/// Pieces each after its length (u32 big-endian).
fn length_prefixed(mut rest: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while rest.len() >= 4 {
        let n = (u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize).min(rest.len() - 4);
        out.push(&rest[4..4 + n]);
        rest = &rest[4 + n..];
    }
    out
}

/// Sync frames of AC-3 or E-AC-3, or frames of Layer II, one after another.
fn sound_frames(mut s: &[u8]) -> Vec<Vec<u8>> {
    let len = |s: &[u8]| crate::eac3::info(s).map(|i| i.len).or(crate::dab_audio::mp2_header(s).map(|h| h.0));
    let mut frames = Vec::new();
    while let Some(n) = len(s).filter(|n| *n <= s.len()) {
        frames.push(s[..n].to_vec());
        s = &s[n..];
    }
    frames
}

enum OnAir {
    T2(crate::dvbt2::LiveDemo),
    T(crate::dvbt::synth::Live),
    S(crate::dvbs::synth::Demo),
}

/// What the demo's subtitles say.
#[wasm_bindgen]
pub fn tv_demo_said() -> Vec<String> {
    crate::tv_text::synth::said().into_iter().map(String::from).collect()
}

/// The demo's live television, an endless cs8 stream at 64/7 MS/s centred on its channel, whose television services
/// carry the demo's clips (`clips`: each after its length, u32 big-endian; 25 frames a second, looped) and their sounds
/// (`sounds`: frames, the same way): a light DVB-T2 multiplex on `channel_hz` with HEVC and E-AC-3, or a DVB-T one with
/// H.264, MPEG-2 and Layer II. Or radio amateurs' DVB-S2 at 2.4 MS/s, with the first of DVB-T's clips.
#[wasm_bindgen]
pub struct TvDemo(OnAir);

#[wasm_bindgen]
impl TvDemo {
    #[wasm_bindgen(constructor)]
    /// `system`: "dvbt2", "dvbt" or "dvbs:1000000"; `variant`: 0 or 1, as `synth_dvbt2`'s.
    pub fn new(system: &str, channel_hz: f64, variant: u8, clips: &[u8], sounds: &[u8], seed: u32) -> Self {
        let clips = length_prefixed(clips);
        let sounds = length_prefixed(sounds).into_iter().map(sound_frames).collect();
        Self(if system == "dvbt" {
            let videos = ["H.264", "MPEG-2"].into_iter().zip(clips).map(|(k, c)| crate::tv::access_units(k, c)).collect();
            OnAir::T(crate::dvbt::synth::Live::demo(videos, sounds, seed as u64))
        } else if system.starts_with("dvbs") {
            let video = clips.first().map(|c| crate::tv::access_units("H.264", c)).unwrap_or_default();
            OnAir::S(crate::dvbs::synth::Demo::new(2.4e6, 0.0, video, sounds.into_iter().next().unwrap_or_default(), seed as u64))
        } else {
            let list = clips.into_iter().map(|c| crate::tv::access_units("HEVC", c)).collect();
            OnAir::T2(crate::dvbt2::LiveDemo::new(channel_hz as u32, variant, list, 25.0, sounds, seed as u64))
        })
    }

    /// The subtitles that the first programme of a DVB-T2 multiplex sends as pictures, drawn by the page, which has the
    /// letters: `codes` end to end (`tv_text::synth::pictures`), and `places` four numbers each (x, y, width, height).
    pub fn subtitles(&mut self, codes: &[u8], places: &[u32]) {
        let OnAir::T2(tx) = &mut self.0 else { return };
        let mut at = 0;
        let shown = places.chunks_exact(4).filter_map(|p| {
            let len = (p[2] * p[3]) as usize;
            let codes = codes.get(at..at + len)?.to_vec();
            at += len;
            Some(crate::dvb_subtitles::synth::Region { x: p[0] as u16, y: p[1] as u16, width: p[2] as usize, depth: 4, codes })
        });
        tx.subtitles(shown.collect());
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        match &mut self.0 {
            OnAir::T2(tx) => tx.next(samples),
            OnAir::T(tx) => tx.next(samples),
            OnAir::S(tx) => tx.next(samples),
        }
    }
}

enum Cutting {
    T2(crate::dvbt2_data::Cutter),
    /// The others have no frames of their own that would do.
    Stretches(crate::tv_live::Slicer),
}

/// Cuts the stream of a TV channel (at its elementary rate, centred on it) into pieces for the frame workers: the
/// T2-frames of DVB-T2, stretches that overlap of the others.
#[wasm_bindgen]
pub struct TvCutter {
    cutter: Cutting,
    cuts: std::collections::VecDeque<(Vec<u8>, Vec<f64>)>,
    meta: Vec<f64>,
}

#[wasm_bindgen]
impl TvCutter {
    /// `system`: "dvbt2", "dvbt", "atsc" or "dtmb", or "dvbs:" and the symbol rate.
    #[wasm_bindgen(constructor)]
    pub fn new(system: &str, fs: f64) -> Self {
        let cutter = match crate::tv_live::System::parse(system) {
            Some(s) => Cutting::Stretches(crate::tv_live::Slicer::new(s, fs)),
            None => Cutting::T2(crate::dvbt2_data::Cutter::new(fs)),
        };
        Self { cutter, cuts: Default::default(), meta: Vec::new() }
    }

    /// The next samples; how many pieces are ready to be taken.
    pub fn push(&mut self, cs8: &[u8]) -> usize {
        match &mut self.cutter {
            Cutting::T2(c) => {
                let mut out = Vec::new();
                c.push(cs8, &mut out);
                self.cuts.extend(out.into_iter().map(|c| {
                    let meta = vec![c.sample as f64, c.at as f64, c.p1.s1 as f64, c.p1.s2 as f64, c.p1.freq_offset_hz];
                    (c.cs8, meta)
                }));
            }
            Cutting::Stretches(s) => {
                s.push(cs8);
                while let Some((cut, at)) = s.take() {
                    self.cuts.push_back((cut, vec![at as f64]));
                }
            }
        }
        self.cuts.len()
    }

    /// The next piece's samples, if one is ready; `meta` then tells about it.
    pub fn take(&mut self) -> Option<Vec<u8>> {
        let (cs8, meta) = self.cuts.pop_front()?;
        self.meta = meta;
        Some(cs8)
    }

    /// Of the piece last taken, for `TvFrames.frame`: where it starts in the stream (samples), and of a T2-frame where
    /// its P1 starts in its samples, S1, S2 and its frequency offset (Hz).
    pub fn meta(&self) -> Vec<f64> {
        self.meta.clone()
    }
}

enum Decoding {
    T2(crate::dvbt2_data::FrameDecoder),
    Stretches(crate::tv_live::StretchDecoder),
}

/// Decodes the pieces one at a time, in a frame worker.
#[wasm_bindgen]
pub struct TvFrames {
    decoder: Decoding,
    fs: f64,
}

#[wasm_bindgen]
impl TvFrames {
    #[wasm_bindgen(constructor)]
    pub fn new(system: &str, fs: f64) -> Self {
        let decoder = match crate::tv_live::System::parse(system) {
            Some(s) => Decoding::Stretches(crate::tv_live::StretchDecoder::new(s, fs)),
            None => Decoding::T2(Default::default()),
        };
        Self { decoder, fs }
    }

    /// A piece cut by `TvCutter` with its `meta`, as bytes for `TvWatch.push`; empty when it did not decode.
    pub fn frame(&mut self, cs8: &[u8], meta: &[f64]) -> Vec<u8> {
        match &mut self.decoder {
            Decoding::T2(d) => {
                let &[_, at, s1, s2, freq_offset_hz] = meta else { return Vec::new() };
                let p1 = crate::dvbt2::P1 { at_us: 0.0, s1: s1 as u8, s2: s2 as u8, quality: 1.0, freq_offset_hz };
                d.frame(&crate::dvbt2_data::cs8_iq(cs8), self.fs, &p1, at as usize).map(|f| f.to_bytes())
            }
            Decoding::Stretches(d) => d.decode(cs8).map(|s| s.to_bytes()),
        }
        .unwrap_or_default()
    }
}

/// What watching a multiplex has come to (`TvWatch.status`).
#[derive(Serialize)]
struct TvStatus {
    services: Vec<crate::mpeg_ts::Service>,
    network_name: Option<String>,
    /// Pieces joined, and of them those lost (not decoded in time, or not at all).
    frames: u32,
    lost: u32,
    /// FEC blocks tried and good, all PLPs of DVB-T2 together; of the other systems, transport stream packets.
    blocks: u32,
    good: u32,
    /// The MER of the last piece decoded, dB.
    mer_db: Option<f32>,
    /// The programme watched, its streams once its PMT came, and whether it is scrambled.
    service: Option<u16>,
    streams: Vec<&'static str>,
    scrambled: bool,
    /// Its video's kind and codec string, once known.
    video: Option<&'static str>,
    codec: Option<String>,
    /// Its sound's kind, and the frames decoded or handed on and those dropped.
    audio: Option<&'static str>,
    sound_frames: u32,
    sound_dropped: u32,
    /// Its teletext and subtitles, in the order `take_cues` counts them.
    texts: Vec<crate::tv_text::Text>,
}

/// What is new of the programme guide (`TvWatch.take_guide`).
#[derive(Serialize)]
struct TvGuide {
    /// The multiplex's clock, in seconds since 1970.
    utc: u64,
    channels: Vec<crate::epg::Listing>,
}

/// The streams of a multiplex, out of the pieces in their order.
enum Joining {
    T2(crate::dvbt2_data::Streams),
    Stretches(crate::tv_live::Joined),
    /// From the radio's own demodulator, in its order already.
    Packets(crate::mpeg_ts::Packets),
}

/// `packets` of a made-up DVB-T multiplex's transport stream, for the tests of a radio that demodulates it itself.
#[wasm_bindgen]
pub fn synth_transport_stream(packets: usize) -> Vec<u8> {
    let mut mux = crate::mpeg_ts::synth::Mux::example_dvbt();
    (0..packets).flat_map(|_| mux.packet()).collect()
}

/// Joins the pieces from the workers in their order into the multiplex's streams, and takes the watched programme's
/// video and sound out of them.
#[wasm_bindgen]
pub struct TvWatch {
    streams: Joining,
    service: Option<u16>,
    scrambled: bool,
    /// The programme's streams, once its PMT came by.
    streams_of: Vec<&'static str>,
    video: Option<crate::tv::Video>,
    units: Vec<crate::tv::Unit>,
    meta: Vec<f64>,
    audio: Option<crate::tv::Audio>,
    sounds: Vec<crate::tv::Sound>,
    sound_meta: Vec<f64>,
    coded_meta: Vec<f64>,
    texts: crate::tv_text::Texts,
    page_meta: Vec<f64>,
    cue_meta: Vec<f64>,
    /// Where the programme is by the last of its video or sound, µs.
    at_us: Option<i64>,
    frames: u32,
    lost: u32,
    mer_db: Option<f32>,
}

impl TvWatch {
    fn texts_of(&self, service: u16) -> Vec<crate::tv_text::Text> {
        match &self.streams {
            Joining::T2(s) => s.texts_of(service),
            Joining::Stretches(j) => j.demux.texts_of(service),
            Joining::Packets(p) => p.demux.texts_of(service),
        }
    }

    fn streams_of(&self, service: u16) -> Option<(Vec<(&'static str, u16)>, bool)> {
        match &self.streams {
            Joining::T2(s) => s.streams_of(service),
            Joining::Stretches(j) => j.demux.streams_of(service),
            Joining::Packets(p) => p.demux.streams_of(service),
        }
    }

    fn pass(&mut self, pids: &[u16]) {
        match &mut self.streams {
            Joining::T2(s) => s.pass(pids),
            Joining::Stretches(j) => j.demux.pass(pids),
            Joining::Packets(p) => p.demux.pass(pids),
        }
    }

    fn take_passed(&mut self) -> Vec<u8> {
        match &mut self.streams {
            Joining::T2(s) => s.take_passed(),
            Joining::Stretches(j) => j.demux.take_passed(),
            Joining::Packets(p) => p.demux.take_passed(),
        }
    }

    /// Joins a piece; its MER, if it is one.
    fn join(&mut self, piece: &[u8], start: f64) -> Option<f32> {
        match &mut self.streams {
            Joining::T2(s) => {
                let f = crate::dvbt2_data::Frame::from_bytes(piece);
                s.push(f.as_ref());
                f.map(|f| f.mer_db)
            }
            Joining::Stretches(j) => {
                let s = crate::tv_live::Stretch::from_bytes(piece)?;
                let _ = j.push(start as u64, &s);
                Some(s.mer_db)
            }
            Joining::Packets(_) => None,
        }
    }

    fn joining(streams: Joining) -> Self {
        Self {
            streams,
            service: None,
            scrambled: false,
            streams_of: Vec::new(),
            video: None,
            units: Vec::new(),
            meta: Vec::new(),
            audio: None,
            sounds: Vec::new(),
            sound_meta: Vec::new(),
            coded_meta: Vec::new(),
            texts: Default::default(),
            page_meta: Vec::new(),
            cue_meta: Vec::new(),
            at_us: None,
            frames: 0,
            lost: 0,
            mer_db: None,
        }
    }

    /// Takes what came of the programme watched.
    fn follow(&mut self) {
        if let Some(id) = self.service {
            // the PMT may change on the way, and so may the scrambling
            if let Some((list, scrambled)) = self.streams_of(id) {
                self.streams_of = list.iter().map(|s| s.0).collect();
                self.scrambled = scrambled;
                // a scrambled picture or sound would only make the decoders fail; of several sounds, the first, best of
                // those that need no decoder of the browser's
                let of = |kinds: &[&str]| list.iter().find(|(k, _)| !scrambled && kinds.contains(k)).copied();
                let video = of(&["HEVC", "H.264", "MPEG-2", "AVS"]);
                let audio = of(&["E-AC-3", "AC-3"]).or(of(&["MPEG audio", "AAC"]));
                let now = (self.video.as_ref().map(|v| (v.kind, v.pid)), self.audio.as_ref().map(|a| (a.kind, a.pid)));
                let texts = self.texts.set(if scrambled { Vec::new() } else { self.texts_of(id) });
                if texts || now != (video, audio) {
                    let pids = [video, audio].into_iter().flatten().map(|s| s.1).chain(self.texts.pids());
                    self.pass(&pids.collect::<Vec<_>>());
                    if now.0 != video {
                        self.video = video.map(|(kind, pid)| crate::tv::Video::new(pid, kind));
                    }
                    if now.1 != audio {
                        self.audio = audio.map(|(kind, pid)| crate::tv::Audio::new(pid, kind));
                    }
                }
            }
        }
        if self.video.is_some() || self.audio.is_some() {
            let passed = self.take_passed();
            if let Some(v) = &mut self.video {
                let units = v.push(&passed);
                if v.kind == "MPEG-2" {
                    self.texts.captions.push(&units);
                }
                self.units.extend(units);
            }
            if let Some(a) = &mut self.audio {
                self.sounds.extend(a.push(&passed));
            }
            let coded = self.audio.as_ref().and_then(|a| a.coded.last()?.pts_us);
            let last = self.units.last().and_then(|u| u.pts_us).or(self.sounds.last().and_then(|s| s.pts_us)).or(coded);
            self.at_us = last.or(self.at_us);
            self.texts.push(&passed, self.at_us);
        }
    }
}

#[wasm_bindgen]
impl TvWatch {
    #[wasm_bindgen(constructor)]
    pub fn new(system: &str) -> Self {
        Self::joining(match crate::tv_live::System::parse(system) {
            Some(s) => Joining::Stretches(crate::tv_live::Joined::new(s)),
            None => Joining::T2(Default::default()),
        })
    }

    /// For a radio whose own demodulator gives the transport stream, which goes to `push_packets`.
    pub fn of_packets() -> Self {
        Self::joining(Joining::Packets(Default::default()))
    }

    /// The next piece from the workers, in order, and where it starts in the stream (samples); empty for one lost or not
    /// decoded.
    pub fn push(&mut self, piece: &[u8], start: f64) {
        self.frames += 1;
        match self.join(piece, start) {
            Some(mer) => self.mer_db = Some(mer),
            None => self.lost += 1,
        }
        self.follow();
    }

    /// The next of the transport stream, cut anywhere, and how well it is received (dB; NaN for not known). Its packets
    /// count as the pieces.
    pub fn push_packets(&mut self, stream: &[u8], mer_db: f32) {
        let Joining::Packets(p) = &mut self.streams else { return };
        p.push(stream);
        (self.frames, self.lost) = (p.good + p.bad, p.bad);
        self.mer_db = Some(mer_db).filter(|v| !v.is_nan());
        self.follow();
    }

    /// The programme to watch, by its service id; a negative one for none.
    pub fn select(&mut self, service: i32) {
        let id = u16::try_from(service).ok();
        if id == self.service {
            return;
        }
        (self.service, self.video, self.audio, self.scrambled) = (id, None, None, false);
        self.streams_of.clear();
        self.units.clear();
        self.sounds.clear();
        (self.texts, self.at_us) = (Default::default(), None);
        self.pass(&[]);
    }

    /// The video's access units since the last call, end to end; `unit_meta` tells them apart.
    pub fn take_units(&mut self) -> Vec<u8> {
        let units = std::mem::take(&mut self.units);
        self.meta = units.iter().flat_map(|u| [u.data.len() as f64, u.key as u8 as f64, u.pts_us.map_or(f64::NAN, |t| t as f64)]).collect();
        units.into_iter().flat_map(|u| u.data).collect()
    }

    /// For each unit last taken: its length, 1 where decoding may begin, its presentation time (µs; NaN for none).
    pub fn unit_meta(&self) -> Vec<f64> {
        self.meta.clone()
    }

    /// The sound decoded since the last call, stereo interleaved, end to end; `sound_meta` tells its frames apart.
    pub fn take_sound(&mut self) -> Vec<f32> {
        let sounds = std::mem::take(&mut self.sounds);
        self.sound_meta = sounds
            .iter()
            .flat_map(|s| [s.pts_us.map_or(f64::NAN, |t| t as f64), s.rate as f64, (s.samples.len() / 2) as f64])
            .collect();
        sounds.into_iter().flat_map(|s| s.samples).collect()
    }

    /// For each frame of sound last taken: the presentation time of its first sample (µs; NaN for none), its sample
    /// rate, and its samples a channel.
    pub fn sound_meta(&self) -> Vec<f64> {
        self.sound_meta.clone()
    }

    /// The frames of sound since the last call that the browser is to decode, end to end; `coded_meta` tells them apart
    /// and `sound_codec` what they are.
    pub fn take_coded(&mut self) -> Vec<u8> {
        let coded = self.audio.as_mut().map(|a| std::mem::take(&mut a.coded)).unwrap_or_default();
        self.coded_meta = coded.iter().flat_map(|c| [c.data.len() as f64, c.pts_us.map_or(f64::NAN, |t| t as f64)]).collect();
        coded.into_iter().flat_map(|c| c.data).collect()
    }

    /// For each of the frames last taken: its length and its presentation time (µs; NaN for none).
    pub fn coded_meta(&self) -> Vec<f64> {
        self.coded_meta.clone()
    }

    /// What the browser's decoder has to know of them (`tv::SoundCodec`), or null.
    pub fn sound_codec(&self) -> Result<JsValue, JsValue> {
        let codec = self.audio.as_ref().and_then(|a| a.codec.as_ref());
        codec.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The pages of teletext that came or changed since the last call, 1000 cells each (`teletext::cell`), end to end;
    /// `page_meta` tells about them.
    pub fn take_pages(&mut self) -> Vec<u32> {
        let pages = self.texts.take_pages();
        self.page_meta = pages.iter().flat_map(|p| {
            let head = [p.number as f64, p.sub as f64, p.at.map_or(f64::NAN, |t| t as f64), p.boxed as u8 as f64];
            head.into_iter().chain(p.links.map(|l| l.unwrap_or(0) as f64))
        }).collect();
        pages.into_iter().flat_map(|p| p.cells).collect()
    }

    /// For each page last taken, ten numbers: its number, which of those that take turns under it, the time it is for (µs;
    /// NaN for none), 1 if it goes over the picture, and its six links (0 for none).
    pub fn page_meta(&self) -> Vec<f64> {
        self.page_meta.clone()
    }

    /// The subtitles that came as pictures since the last call, the areas' pixels (RGBA) end to end; `cue_meta` tells
    /// about them.
    pub fn take_cues(&mut self) -> Vec<u8> {
        let cues = std::mem::take(&mut self.texts.cues);
        self.cue_meta.clear();
        for (text, c) in &cues {
            let at = c.at.map_or(f64::NAN, |t| t as f64);
            self.cue_meta.extend([*text as f64, at, c.for_us as f64, c.screen.0 as f64, c.screen.1 as f64, c.areas.len() as f64]);
            self.cue_meta.extend(c.areas.iter().flat_map(|a| [a.x, a.y, a.width, a.height].map(|v| v as f64)));
        }
        cues.into_iter().flat_map(|(_, c)| c.areas).flat_map(|a| a.rgba).collect()
    }

    /// For each of them: which of the status's `texts` it is of, the time it is for (µs; NaN for none), how long it holds
    /// at most (µs), the width and height of the screen it is made for, and how many areas there are, with four numbers
    /// each: x, y, width and height. Without any the last one goes.
    pub fn cue_meta(&self) -> Vec<f64> {
        self.cue_meta.clone()
    }

    /// What the tables said of the days to come since the last call: the channels with something new, each whole. Null
    /// until the multiplex gave the time, which says what its times mean.
    pub fn take_guide(&mut self) -> Result<JsValue, JsValue> {
        let demuxes = match &mut self.streams {
            Joining::T2(s) => s.demuxes().collect(),
            Joining::Stretches(j) => vec![&mut j.demux],
            Joining::Packets(p) => vec![&mut p.demux],
        };
        let utc = demuxes.iter().filter_map(|d| d.utc()).max();
        let news = utc.map(|utc| TvGuide { utc, channels: demuxes.into_iter().flat_map(|d| d.guide.take()).collect() });
        news.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The video's codec string, once a sequence parameter set came by; "mpeg2" and "avs" for what `TvPictures` decodes.
    pub fn codec(&self) -> Option<String> {
        self.video.as_ref().and_then(|v| v.codec.clone())
    }

    /// Whether the browser's decoder gives pictures of two fields, for `TvPictures` to deinterlace.
    pub fn interlaced(&self) -> bool {
        self.video.as_ref().is_some_and(|v| v.interlaced)
    }

    pub fn status(&self) -> Result<JsValue, JsValue> {
        let (ts, blocks, good) = match &self.streams {
            Joining::T2(s) => {
                let d = s.data();
                (d.ts, d.plps.iter().map(|p| p.blocks).sum(), d.plps.iter().map(|p| p.good).sum())
            }
            Joining::Stretches(j) => (j.demux.summary(), j.good + j.bad, j.good),
            Joining::Packets(p) => (p.demux.summary(), p.good + p.bad, p.good),
        };
        let s = TvStatus {
            services: ts.services,
            network_name: ts.network_name,
            frames: self.frames,
            lost: self.lost,
            blocks,
            good,
            mer_db: self.mer_db,
            service: self.service,
            streams: self.streams_of.clone(),
            scrambled: self.scrambled,
            video: self.video.as_ref().map(|v| v.kind),
            codec: self.codec(),
            audio: self.audio.as_ref().map(|a| a.kind),
            sound_frames: self.audio.as_ref().map_or(0, |a| a.frames),
            sound_dropped: self.audio.as_ref().map_or(0, |a| a.dropped),
            texts: self.texts.all(),
        };
        s.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

enum Pictures {
    Mpeg2(Box<crate::mpeg2::Decoder>),
    Avs(Box<crate::avs::Decoder>),
    /// Decoded by the browser.
    Decoded,
}

/// The pictures of a programme that no browser decodes, MPEG-2 ("mpeg2") and AVS ("avs"), and those of interlaced
/// video that it only decodes: whole, deinterlaced, in the order they are shown.
#[wasm_bindgen]
pub struct TvPictures {
    decoder: Pictures,
    screen: crate::yuv::Screen,
    meta: Vec<f64>,
}

#[wasm_bindgen]
impl TvPictures {
    #[wasm_bindgen(constructor)]
    pub fn new(codec: &str) -> Self {
        let decoder = match codec {
            "mpeg2" => Pictures::Mpeg2(Default::default()),
            "avs" => Pictures::Avs(Default::default()),
            _ => Pictures::Decoded,
        };
        Self { decoder, screen: Default::default(), meta: Vec::new() }
    }

    /// An access unit from `TvWatch`, and its presentation time (µs; NaN for none).
    pub fn push(&mut self, unit: &[u8], pts_us: f64) {
        let pts_us = pts_us.is_finite().then_some(pts_us as i64);
        let mut out = Vec::new();
        match &mut self.decoder {
            Pictures::Mpeg2(d) => d.push(unit, pts_us, &mut out),
            Pictures::Avs(d) => d.push(unit, pts_us, &mut out),
            Pictures::Decoded => {}
        }
        out.into_iter().for_each(|s| self.screen.push(s));
    }

    /// A picture of two fields that the browser decoded: its planes end to end, Y, U and V, or with `pairs` Y and then U
    /// and V in turn (NV12); `aspect` is its width to its height on the screen.
    pub fn push_decoded(&mut self, planes: &[u8], width: usize, height: usize, pairs: bool, aspect_width: u32, aspect_height: u32, pts_us: f64) {
        let Some(frame) = crate::yuv::Frame::of(planes, width, height, pairs) else { return };
        self.screen.push(crate::yuv::Shown {
            frame: std::sync::Arc::new(frame),
            width,
            height,
            aspect: (aspect_width, aspect_height),
            pts_us: Some(pts_us as i64),
            duration_us: 0,
            interlaced: true,
            top_first: true,
        });
    }

    /// The next picture to show, Y, U and V end to end, if one is ready; `meta` then tells about it.
    pub fn take(&mut self) -> Option<Vec<u8>> {
        let s = self.screen.take()?;
        self.meta = vec![
            s.width.next_multiple_of(2) as f64,
            s.height.next_multiple_of(2) as f64,
            s.aspect.0 as f64 / s.aspect.1.max(1) as f64,
            s.pts_us.map_or(f64::NAN, |t| t as f64),
        ];
        Some(s.planes())
    }

    /// Of the picture last taken: its width and height in samples, its width to its height on the screen, and its
    /// presentation time (µs; NaN for none).
    pub fn meta(&self) -> Vec<f64> {
        self.meta.clone()
    }

    /// The stream was interrupted: what comes next has nothing to do with what came before.
    pub fn reset(&mut self) {
        match &mut self.decoder {
            Pictures::Mpeg2(d) => d.reset(),
            Pictures::Avs(d) => d.reset(),
            Pictures::Decoded => {}
        }
        self.screen = Default::default();
    }
}

/// The demo's 5 GHz access points (OFDM beacons at 6 Mb/s) on `channel` as a cs8 capture at 20 MS/s.
#[wasm_bindgen]
pub fn synth_wifi5(channel: u8, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let mut aps = crate::wifi::demo_aps(channel);
    aps.truncate(2);
    for ap in &mut aps {
        ap.ssid = format!("{} 5G", ap.ssid);
        ap.bssid[5] ^= 0x01;
    }
    crate::wifi::synth_capture_ofdm(&aps, crate::wifi::FS, offset_hz, t0, seconds, seed as u64)
}

/// A capture's target as 1 MS/s cu8 for rtl_433 (433/868 MHz devices).
#[wasm_bindgen]
pub fn ism_cu8(cs8: &[u8], fs: f64, offset_hz: f64) -> Vec<u8> {
    crate::ism::cs8_to_cu8(cs8, fs, offset_hz)
}

/// Wireless M-Bus meters in a cs8 stretch centred on `center_hz` (the device monitor): telegrams, whole in it.
#[wasm_bindgen]
pub fn meter_scan(cs8: &[u8], fs: f64, center_hz: f64) -> Result<JsValue, JsValue> {
    let telegrams = crate::wmbus::scan_cs8(cs8, fs, crate::wmbus::CHANNEL_HZ - center_hz);
    telegrams.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Z-Wave networks in a cs8 stretch centred on `center_hz` (the device monitor); null when none.
#[wasm_bindgen]
pub fn zwave_scan(cs8: &[u8], fs: f64, center_hz: f64) -> Result<JsValue, JsValue> {
    let report = crate::zwave::scan_cs8(cs8, fs, center_hz);
    report.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Sigfox messages in a cs8 stretch centred on `center_hz` (the device monitor); null when none.
#[wasm_bindgen]
pub fn sigfox_scan(cs8: &[u8], fs: f64, center_hz: f64) -> Result<JsValue, JsValue> {
    let report = crate::sigfox::scan_cs8(cs8, fs, center_hz);
    report.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Aircraft on ADS-L in a cs8 stretch centred on `center_hz` (the device monitor); null when none.
#[wasm_bindgen]
pub fn adsl_scan(cs8: &[u8], fs: f64, center_hz: f64) -> Result<JsValue, JsValue> {
    let report = crate::adsl::scan_cs8(cs8, fs, center_hz);
    report.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// LoRa packets between `lo_hz` and `hi_hz` from the centre of a cs8 stretch (the device monitor), read from the
/// bytes as needed. `known`: what another decoder has read, four numbers each: from and to, s, and between which
/// frequencies, Hz from the centre.
#[wasm_bindgen]
pub fn lora_scan(cs8: &[u8], fs: f64, lo_hz: f64, hi_hz: f64, known: &[f64]) -> Result<JsValue, JsValue> {
    let known: Vec<crate::lora::Known> = known.chunks_exact(4).map(|k| crate::lora::Known { from_s: k[0], to_s: k[1], lo_hz: k[2], hi_hz: k[3] }).collect();
    let read = |at: usize, out: &mut [Complex32]| {
        for (i, o) in out.iter_mut().enumerate() {
            let k = 2 * (at + i);
            *o = Complex32::new(cs8[k] as i8 as f32 / 128.0, cs8[k + 1] as i8 as f32 / 128.0);
        }
    };
    let packets = crate::lora::scan_by(cs8.len() / 2, fs, lo_hz, hi_hz, &known, read);
    packets.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Zigbee and Thread networks in a cs8 stretch from the 2.4 GHz band (the device monitor); null when none.
#[wasm_bindgen]
pub fn wpan_scan(cs8: &[u8], fs: f64, center_hz: f64) -> Result<JsValue, JsValue> {
    let mut iq = cs8_to_complex(cs8);
    let mean = iq.iter().sum::<Complex32>() / iq.len().max(1) as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    crate::wpan::report(&iq, fs, center_hz).serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Bluetooth Classic connections in a cs8 stretch from the 2.4 GHz band (the device monitor); null when none.
#[wasm_bindgen]
pub fn btc_scan(cs8: &[u8], fs: f64, center_hz: f64) -> Result<JsValue, JsValue> {
    let mut iq = cs8_to_complex(cs8);
    let mean = iq.iter().sum::<Complex32>() / iq.len().max(1) as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    crate::btc::report(&iq, fs, center_hz).serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Public audio broadcasts and drones in Bluetooth LE, in a cs8 stretch from the 2.4 GHz band (the device monitor); null
/// when none.
#[wasm_bindgen]
pub fn ble_scan(cs8: &[u8], fs: f64, center_hz: f64) -> Result<JsValue, JsValue> {
    let mut iq = cs8_to_complex(cs8);
    let mean = iq.iter().sum::<Complex32>() / iq.len().max(1) as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    let packets = crate::ble::scan(&iq, fs, center_hz);
    let r = crate::ble::summed(&packets, iq.len() as f64 / fs).and_then(crate::ble::Report::public);
    r.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Adds what `add` puts into a complex buffer onto a cs8 one.
fn to_cs8(x: &[Complex32]) -> Vec<u8> {
    x.iter().flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]).collect()
}

/// The demo's pagers: a POCSAG network ("POCSAG") or a FLEX one ("FLEX") as cs8 at `fs`, `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_pager(protocol: &str, fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    to_cs8(&crate::pager::synth_capture(protocol, seconds, fs, offset_hz, 0.03, seed as u64))
}

/// The demo's satellites as cs8 at `fs`, `offset_hz` from the centre: "meteor" (LRPT) or "orbcomm", `doppler_hz` off
/// their channel.
#[wasm_bindgen]
pub fn synth_satellite(which: &str, fs: f64, offset_hz: f64, doppler_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let pass = crate::psk::Pass { seconds, fs, offset_hz: offset_hz + doppler_hz, doppler_hz_s: -20.0, drift_ppm: 0.0, noise: 0.03, start_s: 0.0 };
    to_cs8(&if which == "meteor" { crate::meteor::synth(&pass, seed as u64) } else { crate::orbcomm::synth(31, &pass, seed as u64) })
}

/// A radio that calls another by tones (ZVEI) and speaks, as cs8 at `fs`, `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_called(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    to_cs8(&crate::nfm::synth_called(fs, offset_hz, seconds, 0.1, seconds - 0.05, ("ZVEI", "31415", 70.0), 0.03, seed as u64))
}

/// The demo's analogue radio as cs8 at `fs`, `offset_hz` from the centre: speech keyed from `on_s` to `off_s`, over
/// a CTCSS tone (`tone_hz` over 0) or a DCS code (`dcs` over 0, its three digits).
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn synth_fm_voice(fs: f64, offset_hz: f64, seconds: f64, on_s: f64, off_s: f64, tone_hz: f32, dcs: u16, seed: u32) -> Vec<u8> {
    let squelch = if tone_hz > 0.0 {
        crate::nfm::Squelch::Tone(tone_hz)
    } else if dcs > 0 {
        crate::nfm::Squelch::Dcs(crate::nfm::Dcs { code: dcs, inverted: false })
    } else {
        crate::nfm::Squelch::None
    };
    to_cs8(&crate::nfm::synth(fs, offset_hz, seconds, on_s, off_s, true, squelch, 0.03, 0.0, seed as u64))
}

/// The demo's DME beacon (a TACAN with `tacan`) as cs8 at `fs`: pulse pairs `spacing_us` apart, `rate` a second, on a
/// carrier `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_dme(fs: f64, offset_hz: f64, seconds: f64, spacing_us: f64, rate: f64, tacan: bool, seed: u32) -> Vec<u8> {
    to_cs8(&crate::dme::synth(fs, offset_hz, seconds, spacing_us, 3.5, rate, tacan, 0.03, 0.0, seed as u64))
}

/// The demo's trunked network: its control channel as cs8 at `fs`, `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_mpt1327(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let mut x = noise((seconds * fs) as usize, 0.03, seed);
    for (v, s) in x.iter_mut().zip(crate::mpt1327::synth(4321, fs, offset_hz, seconds, 0.35)) {
        *v += s;
    }
    to_cs8(&x)
}

/// The demo's buses and trams that ask for green, as cs8 at `fs`, `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_r09(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let mut x = noise((seconds * fs) as usize, 0.03, seed);
    for (v, s) in x.iter_mut().zip(crate::r09::synth(fs, offset_hz, seconds, 0.35)) {
        *v += s;
    }
    to_cs8(&x)
}

/// The demo's TETRAPOL cell: its control channel as cs8 at `fs`, `offset_hz` from the centre, `t0` seconds into the two
/// in which the cell introduces itself once.
#[wasm_bindgen]
pub fn synth_tetrapol(fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let mut x = noise((seconds * fs) as usize, 0.03, seed);
    for (v, s) in x.iter_mut().zip(crate::tetrapol::DEMO.on_air(false, t0, seconds, fs, offset_hz, 0.0, 0.35, seed as u64)) {
        *v += s;
    }
    to_cs8(&x)
}

/// The demo's navigation satellites as cs8 at `fs`, those of one band (`gnss::Band::class`), its frequency `offset_hz`
/// from the centre, `t` seconds into the demo: each fading in and out over minutes and moving by its Doppler, the demo
/// radio's clock 1.2 ppm fast.
#[wasm_bindgen]
pub fn synth_gnss(band: &str, fs: f64, offset_hz: f64, seconds: f64, t: f64, seed: u32) -> Vec<u8> {
    use crate::gnss::{Band, OnAir, System::*};
    const L1: [(crate::gnss::System, i16, f64, f64); 14] = [
        (Gps, 2, 46.0, 0.0), (Gps, 5, 41.0, 1.1), (Gps, 12, 44.0, 2.3), (Gps, 13, 37.0, 3.0), (Gps, 15, 33.0, 4.2), (Gps, 18, 39.0, 5.1), (Gps, 25, 43.0, 0.6),
        (Gps, 29, 35.0, 2.8), (Galileo, 7, 45.0, 0.4), (Galileo, 19, 41.0, 2.0), (Galileo, 30, 38.0, 3.6), (Beidou, 23, 44.0, 1.6), (Beidou, 37, 40.0, 4.7),
        (Sbas, 123, 40.0, 0.4),
    ];
    const B1I: [(crate::gnss::System, i16, f64, f64); 6] =
        [(Beidou, 6, 38.0, 0.9), (Beidou, 21, 45.0, 2.0), (Beidou, 23, 42.0, 1.6), (Beidou, 29, 39.0, 5.5), (Beidou, 37, 44.0, 4.7), (Beidou, 44, 37.0, 4.4)];
    const G1: [(crate::gnss::System, i16, f64, f64); 6] =
        [(Glonass, -4, 44.0, 0.2), (Glonass, -3, 38.0, 1.9), (Glonass, 1, 46.0, 3.3), (Glonass, 2, 41.0, 4.8), (Glonass, 5, 39.0, 5.9), (Glonass, 6, 43.0, 2.6)];
    let Some(band) = Band::ALL.into_iter().find(|b| b.class() == band) else { return Vec::new() };
    let sky = match band {
        Band::L1 => &L1[..],
        Band::B1I => &B1I,
        Band::G1 => &G1,
    };
    let clock = 1.2e-6 * band.hz();
    let on_air: Vec<OnAir> = sky
        .iter()
        .map(|&(system, prn, cn0_db, phase)| OnAir {
            system,
            prn,
            cn0_db: cn0_db + 3.0 * (t / 240.0 + phase).sin(),
            // a geostationary one only sways
            offset_hz: clock + if system == Sbas { 60.0 } else { 3_500.0 } * (t / 900.0 + phase).sin(),
            phase: 50.0 + 47.0 * prn.unsigned_abs() as f64 % 400.0,
        })
        .collect();
    let x = crate::gnss::synth(band, &on_air, fs, offset_hz, seconds, seed as u64);
    to_cs8(&x.iter().map(|v| v * 0.12).collect::<Vec<_>>())
}

/// The demo's Iridium ring alerts as cs8 at `fs`, `offset_hz` from the centre, `doppler_hz` off it.
#[wasm_bindgen]
pub fn synth_iridium(fs: f64, offset_hz: f64, seconds: f64, doppler_hz: f64, seed: u32) -> Vec<u8> {
    to_cs8(&crate::iridium::synth(fs, offset_hz, seconds, doppler_hz, 0.03, 0.0, seed as u64))
}

fn onto_cs8(cs8: &mut [u8], add: impl FnOnce(&mut [Complex32])) {
    let mut x = cs8_to_complex(cs8);
    add(&mut x);
    for (b, v) in cs8.chunks_exact_mut(2).zip(&x) {
        b[0] = (v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
        b[1] = (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
    }
}

/// The demo's Bluetooth Classic connections (a headset call and music), added onto a cs8 buffer centred on `center_hz`, `t0`
/// seconds into their hopping.
#[wasm_bindgen]
pub fn add_btc(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64) {
    onto_cs8(cs8, |x| crate::btc::add_demo(x, fs, center_hz, t0));
}

/// The demo's Bluetooth LE: two public audio broadcasts and a drone in the long-range radio near `lat`, `lon`, added onto
/// a cs8 buffer centred on `center_hz`, `t0` seconds into their schedule.
#[wasm_bindgen]
pub fn add_ble(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64, lat: f64, lon: f64) {
    onto_cs8(cs8, |x| crate::ble::add_demo(x, fs, center_hz, t0, lat, lon));
}

/// The demo's glider (ADS-L) and paraglider (FANET) near `lat`, `lon`, added onto a cs8 buffer centred on
/// `center_hz`, `t0` seconds into their schedule.
#[wasm_bindgen]
pub fn add_gliders(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64, lat: f64, lon: f64) {
    onto_cs8(cs8, |x| {
        crate::adsl::add_demo(x, fs, center_hz, t0, lat, lon);
        crate::lora::add_fanet_demo(x, fs, center_hz, t0, lat, lon);
    });
}

/// The demo's NB-IoT carrier as cs8 at `fs`, `offset_hz` from the centre, `t0` seconds into its frames.
#[wasm_bindgen]
pub fn synth_nbiot(fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::nbiot::synth::downlink(fs, offset_hz, t0, seconds, 0.02, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// The demo's 3G cell on `freq_hz` as cs8 at `fs` around `center_hz`, `t0` seconds into its frames, heard by a
/// radio whose clock is `slow_ppm` slow.
#[wasm_bindgen]
pub fn synth_umts(fs: f64, center_hz: f64, freq_hz: f64, slow_ppm: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::umts::synth::downlink(fs, center_hz, freq_hz, slow_ppm, t0, seconds, 0.02, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// The demo's Zigbee and Thread networks, added onto a cs8 buffer centred on `center_hz`, `t0` seconds into their
/// schedule.
#[wasm_bindgen]
pub fn add_wpan(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64) {
    let mut x = cs8_to_complex(cs8);
    crate::wpan::add_demo(&mut x, fs, center_hz, t0);
    for (b, v) in cs8.chunks_exact_mut(2).zip(&x) {
        b[0] = (v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
        b[1] = (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
    }
}

/// The demo's LoRa transmitters (two Meshtastic nodes on 869.525 MHz, a LoRaWAN sensor on 868.1 MHz) in a cs8
/// capture centred on `center_hz`, `t0` seconds into the demo, around `lat`, `lon`.
#[wasm_bindgen]
pub fn synth_lora(fs: f64, center_hz: f64, t0: f64, seconds: f64, lat: f64, lon: f64, seed: u32) -> Vec<u8> {
    crate::lora::synth_demo(fs, center_hz, t0, seconds, (lat, lon), seed as u64)
}

/// The same transmitters added onto a cs8 buffer that already holds the scene's other signals.
#[wasm_bindgen]
pub fn add_lora(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64, lat: f64, lon: f64) {
    let mut x = cs8_to_complex(cs8);
    crate::lora::add_demo(&mut x, fs, center_hz, t0, (lat, lon));
    for (b, v) in cs8.chunks_exact_mut(2).zip(&x) {
        b[0] = (v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
        b[1] = (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
    }
}

/// The demo's water meter (wireless M-Bus), added onto a cs8 buffer centred on `center_hz` that already holds the
/// scene's other signals, `t0` seconds into its schedule.
#[wasm_bindgen]
pub fn add_meter(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64) {
    let mut x = cs8_to_complex(cs8);
    let off = crate::wmbus::CHANNEL_HZ - center_hz;
    crate::wmbus::add_demo(&mut x, fs, off, t0);
    // a second, Diehl/IZAR meter whose readings the app can show, 40 kHz up the same channel
    crate::wmbus::add_demo_prios(&mut x, fs, off + 40e3, t0);
    for (b, v) in cs8.chunks_exact_mut(2).zip(&x) {
        b[0] = (v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
        b[1] = (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
    }
}

/// The demo's gas meter (wireless M-Bus mode N on 169.43125 MHz), added onto a cs8 buffer centred on `center_hz`,
/// `t0` seconds into its schedule.
#[wasm_bindgen]
pub fn add_meter_n(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64) {
    onto_cs8(cs8, |x| crate::wmbus::add_demo_n(x, fs, center_hz, t0));
}

/// Complex noise of power `level`² in each of I and Q.
fn noise(n: usize, level: f32, seed: u32) -> Vec<Complex32> {
    let mut rng = crate::ofdm::synth::Rng(seed as u64 * 0x9E37_79B9 + 1);
    (0..n).map(|_| Complex32::new(rng.gauss() * level, rng.gauss() * level)).collect()
}

/// The demo's digital selective calls on VHF channel 70, as cs8 at `fs`, `offset_hz` from the centre, `t0` seconds
/// into their schedule.
#[wasm_bindgen]
pub fn synth_dsc(fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let mut x = noise((fs * seconds) as usize, 0.03, seed);
    crate::dsc::add_demo(&mut x, fs, offset_hz, t0);
    to_cs8(&x)
}

/// The demo satellite's 9600 bit/s packet telemetry, as cs8 at `fs`, `offset_hz` from the centre, `t0` seconds into
/// its schedule.
#[wasm_bindgen]
pub fn synth_packet(fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let mut x = noise((fs * seconds) as usize, 0.03, seed);
    crate::g3ruh::add_demo(&mut x, fs, offset_hz, t0);
    to_cs8(&x)
}

/// The demo's Z-Wave network, added onto a cs8 buffer centred on `center_hz`, `t0` seconds into its schedule.
#[wasm_bindgen]
pub fn add_zwave(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64) {
    let mut x = cs8_to_complex(cs8);
    crate::zwave::add_demo(&mut x, fs, center_hz, t0);
    for (b, v) in cs8.chunks_exact_mut(2).zip(&x) {
        b[0] = (v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
        b[1] = (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
    }
}

/// ExpressLRS links in a cs8 stretch centred on `center_hz` (the device monitor); null when none.
#[wasm_bindgen]
pub fn elrs_scan(cs8: &[u8], fs: f64, center_hz: f64) -> Result<JsValue, JsValue> {
    let report = crate::elrs::scan_cs8(cs8, fs, center_hz);
    report.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// The demo's drone, added onto a cs8 buffer the same way.
#[wasm_bindgen]
pub fn add_elrs(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64) {
    let mut x = cs8_to_complex(cs8);
    crate::elrs::add_demo(&mut x, fs, center_hz, t0);
    for (b, v) in cs8.chunks_exact_mut(2).zip(&x) {
        b[0] = (v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
        b[1] = (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
    }
}

/// The demo's Sigfox sensor, added onto a cs8 buffer the same way.
#[wasm_bindgen]
pub fn add_sigfox(cs8: &mut [u8], fs: f64, center_hz: f64, t0: f64) {
    let mut x = cs8_to_complex(cs8);
    crate::sigfox::add_demo(&mut x, fs, center_hz, t0);
    for (b, v) in cs8.chunks_exact_mut(2).zip(&x) {
        b[0] = (v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
        b[1] = (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
    }
}

/// The demo's weather station (868 MHz FSK, every 16 s) as a cs8 capture at `fs`, `offset_hz` from the centre,
/// `t0` seconds into its schedule.
#[wasm_bindgen]
pub fn synth_ism(fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::ism::synth_station(fs, offset_hz, t0, seconds, seed as u64)
}

/// The demo's gate remote (fixed-code OOK, no rtl_433 decoder knows it), pressed every 9 s, as cs8.
#[wasm_bindgen]
pub fn synth_remote(fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::ism::synth_remote(fs, offset_hz, t0, seconds, seed as u64)
}


/// RDS from the MPX a listener hands over, in its own worker: the last ~4 s are decoded on each call and merged
/// into the station.
#[wasm_bindgen]
pub struct RdsDecoder {
    fs: f64,
    mpx: Vec<f32>,
    keep: usize,
    acc: rds::Accumulator,
}

#[wasm_bindgen]
impl RdsDecoder {
    #[wasm_bindgen(constructor)]
    pub fn new(fs_mpx: f64) -> Self {
        Self { fs: fs_mpx, mpx: Vec::new(), keep: (fs_mpx * 4.0) as usize, acc: rds::Accumulator::new() }
    }

    pub fn push(&mut self, mpx: &[f32]) {
        self.mpx.extend_from_slice(mpx);
        if self.mpx.len() > self.keep * 2 {
            self.mpx.drain(..self.mpx.len() - self.keep);
        }
    }

    pub fn decode(&mut self) -> Result<JsValue, JsValue> {
        let start = self.mpx.len().saturating_sub(self.keep);
        let d = rds::decode_mpx(&self.mpx[start..], self.fs);
        self.acc.add(&d.groups);
        serde_wasm_bindgen::to_value(&self.acc.station()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// HD Radio beside an FM station that is listened to, in its own worker too: the station's names, what its programmes
/// play, and the sound of one of them.
#[wasm_bindgen]
pub struct HdRadioListener {
    inner: crate::hdradio::Listener,
    lengths: Vec<u32>,
}

#[wasm_bindgen]
impl HdRadioListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { inner: crate::hdradio::Listener::new(fs, offset_hz), lengths: Vec::new() }
    }

    /// Whether a stream at `fs` holds the whole of a station `offset_hz` from its middle.
    pub fn fits(fs: f64, offset_hz: f64) -> bool {
        crate::hdradio::fits(fs, offset_hz)
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.inner.push(&cs8_to_complex(cs8));
    }

    /// The programme to play, from 1, or none.
    pub fn select(&mut self, program: Option<u8>) {
        self.inner.select(program);
    }

    /// Its frames of AAC since the last call, end to end; `frame_lengths` tells them apart.
    pub fn take_frames(&mut self) -> Vec<u8> {
        let frames = self.inner.take_frames();
        self.lengths = frames.iter().map(|f| f.len() as u32).collect();
        frames.concat()
    }

    pub fn frame_lengths(&self) -> Vec<u32> {
        self.lengths.clone()
    }

    /// `dab_audio::Codec` of those frames; null until there was one.
    pub fn codec(&self) -> Result<JsValue, JsValue> {
        self.inner.codec().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Null until a block of the station's information has passed its checksum.
    pub fn station(&self) -> Result<JsValue, JsValue> {
        self.inner.station().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's HD Radio, added onto a cs8 buffer that holds the FM station `offset_hz` from its middle.
#[wasm_bindgen]
pub fn add_hd_radio(cs8: &mut [u8], fs: f64, offset_hz: f64) {
    let mut x = cs8_to_complex(cs8);
    crate::hdradio::synth::add_demo(&mut x, fs, offset_hz);
    for (b, v) in cs8.chunks_exact_mut(2).zip(&x) {
        b[0] = (v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
        b[1] = (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
    }
}

/// How long the demo's HD Radio plays before it starts over, seconds.
#[wasm_bindgen]
pub fn hd_radio_loop_s() -> f64 {
    crate::hdradio::synth::LOOP_S
}

/// APRS on 144.800 MHz: IQ around the channel (`offset_hz` from the tuned frequency) in; stations and the recent
/// packets out.
#[wasm_bindgen]
pub struct AprsListener {
    inner: crate::aprs::Listener,
}

#[wasm_bindgen]
impl AprsListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { inner: crate::aprs::Listener::new(fs, offset_hz) }
    }

    /// New samples; returns how many packets they completed.
    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn packets(&self) -> f64 {
        self.inner.stations.packets as f64
    }

    /// Stations heard in the last `max_age_s`, most recent first.
    pub fn stations(&self, max_age_s: f64) -> Result<JsValue, JsValue> {
        self.inner
            .stations
            .recent(self.inner.seconds(), max_age_s)
            .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The last packets, oldest first.
    pub fn log(&self) -> Result<JsValue, JsValue> {
        self.inner
            .stations
            .log
            .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's APRS channel around (lat, lon), `t0` seconds in, as cs8 at `fs` with the channel `offset_hz` from
/// the centre.
#[wasm_bindgen]
pub fn synth_aprs(fs: f64, offset_hz: f64, t0: f64, seconds: f64, lat: f64, lon: f64, seed: u32) -> Vec<u8> {
    crate::aprs::synth_capture(lat, lon, t0, seconds, fs, offset_hz, seed as u64)
}

/// A pulse capture: IQ streamed at `fs` for several seconds, of which only the pulses are kept (radar.rs), handed over
/// by `finish` as bytes for `Identifier::identify_pulses`.
#[wasm_bindgen]
pub struct PulseCapture {
    fs: f64,
    detector: crate::radar::Detector,
}

#[wasm_bindgen]
impl PulseCapture {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64) -> Self {
        Self { fs, detector: crate::radar::Detector::new(fs) }
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.detector.push_cs8(cs8);
    }

    /// Samples taken so far.
    pub fn samples(&self) -> f64 {
        self.detector.samples() as f64
    }

    pub fn finish(&mut self) -> Vec<u8> {
        std::mem::replace(&mut self.detector, crate::radar::Detector::new(self.fs)).finish().to_bytes()
    }
}

/// The demo's radars (radar.rs `demo`) as pulse captures at `fs`.
#[wasm_bindgen]
pub fn synth_radar(kind: &str, fs: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::radar::capture(&crate::radar::demo(kind, seed as u64), fs, seconds, seed as u64).to_bytes()
}

/// The demo's street on 5.9 GHz as cs8 at 10 MS/s, `offset_hz` from the centre: two cars, a bus, a tram, and a traffic
/// light that sends its phases, its crossing's map and a roadworks warning. They are around the demo's home.
#[wasm_bindgen]
pub fn synth_v2x(offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    use crate::v2x::{Place, Stack, SynthStation};
    // the farther up the street, the faster; a tram the other way
    let place = |last: u8| Place {
        lat: 52.23 + 0.0009 * last as f64,
        lon: 21.01 + 0.0004 * last as f64,
        speed_kmh: Some(if last == 9 { 0.0 } else { 24.0 + 9.0 * last as f64 }),
        heading: Some(if last == 4 { 195.0 } else { 15.0 }),
    };
    let vehicle = |kind: u8, last: u8, period: f64| SynthStation {
        kind,
        mac: [0x02, 0x5E, 0x00, 0x00, 0x00, last.wrapping_add(seed as u8)],
        messages: vec![2],
        period_s: period,
        phase_s: 0.011 * last as f64,
        signed: true,
        stack: Stack::Etsi,
        cause: (0, 0),
        place: place(last),
        level: 0.45,
    };
    let light = SynthStation { messages: vec![4, 4, 5, 4, 1], signed: false, cause: (3, 0), level: 0.35, ..vehicle(15, 9, 0.1) };
    let st = [vehicle(5, 1, 0.1), vehicle(5, 2, 0.25), vehicle(6, 3, 0.1), vehicle(11, 4, 0.2), light];
    to_cs8(&crate::v2x::synth(&st, offset_hz, seconds, 0.02, seed as u64))
}

/// The demo's C-V2X as cs8 at 20 MS/s, the channel of 20 MHz `offset_hz` from the centre: two cars and a lorry farther
/// up the same street, and a roadside unit that warns of a broken-down vehicle.
#[wasm_bindgen]
pub fn synth_cv2x(offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    use crate::cv2x::{Air, SynthCar};
    use crate::v2x::{Place, Stack, SynthStation};
    let car = |last: u8, kind: u8, first: usize, hz: f64| SynthCar {
        station: SynthStation {
            kind,
            mac: [0x02, 0x5E, 0x00, 0x00, 0x01, last.wrapping_add(seed as u8)],
            messages: vec![2],
            period_s: 0.1,
            phase_s: 0.017 * last as f64,
            signed: true,
            stack: Stack::Etsi,
            cause: (0, 0),
            place: Place {
                lat: 52.236 + 0.0009 * last as f64,
                lon: 21.013 + 0.0004 * last as f64,
                speed_kmh: Some(if kind == 15 { 0.0 } else { 30.0 + 7.0 * last as f64 }),
                heading: Some(15.0),
            },
            level: 0.8,
        },
        from: 0x5E_0100 + (last as u32) + (seed & 0xFF),
        subchannels: (first, 2),
        mcs: 7,
        gap: 0,
        hz,
        ciphered: false,
    };
    let mut unit = car(4, 15, 8, 0.0);
    unit.station.messages = vec![1, 2];
    unit.station.cause = (91, 0);
    // two of them in the same millisecond, side by side
    let mut beside = car(2, 5, 5, 300.0);
    beside.station.phase_s = 0.017;
    let air = Air { pool: (10, 10), fs: 20e6, offset_hz, seconds, noise: 0.03 };
    to_cs8(&crate::cv2x::synth(&[car(1, 5, 0, -200.0), beside, car(3, 8, 3, 150.0), unit], &air, seed as u64))
}

/// A long narrow capture: IQ streamed at `fs`, the band `offset_hz` from the tuned frequency moved to zero and
/// decimated by `factor`, kept until `finish` hands it over as cs8 (scaled to use the bytes well).
#[wasm_bindgen]
pub struct NarrowCapture {
    mixer: fm::Mixer,
    stages: Vec<crate::filter::ComplexDecimator>,
    out: Vec<Complex32>,
    buf: Vec<Complex32>,
    buf2: Vec<Complex32>,
}

#[wasm_bindgen]
impl NarrowCapture {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64, factor: u32) -> Self {
        use crate::filter::{ComplexDecimator, lowpass};
        let mut stages = Vec::new();
        let (mut d, mut rate) = (factor.max(1) as usize, fs);
        while d > 1 {
            let k = (2..=10).rev().find(|k| d % k == 0).unwrap_or(d);
            let out = rate / k as f64;
            stages.push(ComplexDecimator::new(lowpass(8 * k + 1, out * 0.42, rate), k));
            rate = out;
            d /= k;
        }
        Self { mixer: fm::Mixer::new(offset_hz, fs), stages, out: Vec::new(), buf: Vec::new(), buf2: Vec::new() }
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.buf = cs8_to_complex(cs8);
        self.mixer.process(&mut self.buf);
        for st in self.stages.iter_mut() {
            self.buf2.clear();
            st.process(&self.buf, &mut self.buf2);
            std::mem::swap(&mut self.buf, &mut self.buf2);
        }
        self.out.extend_from_slice(&self.buf);
    }

    /// Output samples so far.
    pub fn samples(&self) -> u32 {
        self.out.len() as u32
    }

    /// The capture as cs8, the largest components (bar a few in a thousand) at ±100.
    pub fn finish(&mut self) -> Vec<u8> {
        let mut mags: Vec<f32> = self.out.iter().step_by(7).map(|v| v.re.abs().max(v.im.abs())).collect();
        mags.sort_by(f32::total_cmp);
        let top = mags.get(mags.len() * 998 / 1000).copied().unwrap_or(1.0).max(1e-6);
        let k = 100.0 / top;
        let out = std::mem::take(&mut self.out);
        out.iter()
            .flat_map(|v| [(v.re * k).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * k).round().clamp(-127.0, 127.0) as i8 as u8])
            .collect()
    }
}

/// The hydrogen line (hydrogen.rs), from stretches of samples in turns at two places around it.
#[wasm_bindgen]
#[derive(Default)]
pub struct HydrogenListener(crate::hydrogen::Hydrogen);

#[wasm_bindgen]
impl HydrogenListener {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, cs8: &[u8], fs: f64, center_hz: f64) {
        self.0.push(&cs8_to_complex(cs8), fs, center_hz);
    }

    /// Undefined until the radio was at both places.
    pub fn profile(&self) -> Result<JsValue, JsValue> {
        match self.0.profile() {
            Some(p) => p.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string())),
            None => Ok(JsValue::UNDEFINED),
        }
    }
}

/// Whether Galileo's satellites are the real ones (galileo.rs), from a stream at `fs` with 1575.42 MHz in its middle.
#[wasm_bindgen]
pub struct GalileoListener(crate::galileo::Listener);

#[wasm_bindgen]
impl GalileoListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64) -> Self {
        Self(crate::galileo::Listener::new(fs, crate::osnma::Trust::galileo()))
    }

    /// `now_unix`: the computer's clock, seconds, if what comes is on air now.
    pub fn push(&mut self, cs8: &[u8], now_unix: Option<f64>) {
        self.0.push(&cs8_to_complex(cs8), now_unix);
    }

    pub fn interrupted(&mut self) {
        self.0.interrupted();
    }

    pub fn report(&self) -> Result<JsValue, JsValue> {
        self.0.report().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's Galileo: satellites on air at `fs` from `now_unix` on, and a listener that takes their made-up operator for the
/// real one. Nothing else in the app does.
#[wasm_bindgen]
pub struct GalileoDemo {
    on_air: crate::galileo::Transmitter,
    listener: crate::galileo::Listener,
    fs: f64,
    /// The computer's time at the end of what was pushed.
    now: f64,
}

#[wasm_bindgen]
impl GalileoDemo {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, now_unix: f64) -> Self {
        let sky = [(7, 45.0, 2_300.0, -0.5), (11, 42.0, -1_600.0, 0.3), (19, 43.5, 400.0, 0.1), (30, 40.0, -2_900.0, 0.4)];
        let gst = crate::osnma::galileo_time(now_unix);
        let operator = crate::osnma::Operator::new("demo", &sky.map(|s| s.0), gst);
        let air = sky.map(|(prn, cn0_db, offset_hz, drift_hz_s)| crate::galileo::OnAir { prn, cn0_db, offset_hz, drift_hz_s, delay_s: 0.07 + 6e-4 * prn as f64 });
        let listener = crate::galileo::Listener::new(fs, operator.trust());
        Self { on_air: crate::galileo::Transmitter::new(operator, &air, gst, fs, 1, gst as u64), listener, fs, now: now_unix.floor() }
    }

    /// The next `samples` as cs8.
    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        self.on_air.next(samples).iter().flat_map(|v| [v.re, v.im]).map(|v| (v * 24.0).round().clamp(-127.0, 127.0) as i8 as u8).collect()
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.now += cs8.len() as f64 / 2.0 / self.fs;
        self.listener.push(&cs8_to_complex(cs8), Some(self.now));
    }

    pub fn report(&self) -> Result<JsValue, JsValue> {
        self.listener.report().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The noise of a radio at `center_hz` with the hydrogen of two arms of the Milky Way in it, as cs8, for the demo.
#[wasm_bindgen]
pub fn synth_hydrogen(fs: f64, center_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let clouds = [(-12.0, 14.0, 0.09), (38.0, 8.0, 0.035), (-52.0, 10.0, 0.025)];
    crate::hydrogen::synth(fs, center_hz, seconds, &clouds, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// One of the other navigation beacons ("gs", "outer", "middle", "inner" or "ndb", see vor.rs), as cs8 at `fs`, for the demo.
#[wasm_bindgen]
pub fn synth_navaid(fs: f64, offset_hz: f64, seconds: f64, kind: &str, ddm: f64, ident: &str, seed: u32) -> Vec<u8> {
    crate::vor::synth_beacon(fs, offset_hz, seconds, kind, ddm, ident, 0.4, 0.15, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// A VOR on `radial_deg` (NaN: a localizer with `ddm` instead) named `ident`, as cs8 at `fs`, `offset_hz` from
/// the centre, for the demo.
#[wasm_bindgen]
pub fn synth_vor(fs: f64, offset_hz: f64, seconds: f64, radial_deg: f64, ddm: f32, ident: &str, seed: u32) -> Vec<u8> {
    let vor = (!radial_deg.is_nan()).then_some(radial_deg);
    crate::vor::synth(fs, offset_hz, seconds, vor, ddm, ident, 0.4, 0.15, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// The demo's GSM cells as cs8 at `fs`, `offset_hz` from the centre: a public one (ARFCN 89, 952.8 MHz) or the
/// railway's (ARFCN 957, 921.6 MHz).
#[wasm_bindgen]
pub fn synth_gsm(fs: f64, offset_hz: f64, seconds: f64, railway: bool, seed: u32) -> Vec<u8> {
    let fn0 = 51 * (1000 + seed % 1000) - 3;
    let cell = if railway { crate::gsm::demo_railway_cell() } else { crate::gsm::demo_cell() };
    crate::gsm::synth_capture(&cell, fn0, seconds, fs, offset_hz, 0.0, 0.05, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// The demo's LTE cells (0: 801 MHz, 10 MHz; 1: 811 MHz, 10 MHz; 2: 1842.5 MHz, 15 MHz; 3: 2595 MHz, 10 MHz,
/// TDD) as cs8 at `fs`, each `offsets[i]` from the centre, starting at frame number `t0 · 100`.
#[wasm_bindgen]
pub fn synth_lte(fs: f64, offsets: &[f64], which: &[u32], t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    use crate::lte_cell::synth::{Cell, downlink, sib1_bits_warning};
    use crate::lte_warnings::synth as warning;
    let n = (seconds * fs) as usize;
    let mut sum = vec![Complex32::default(); n];
    let ms = (seconds * 1e3).ceil() as usize + 1;
    let sfn0 = ((t0 * 100.0) as u64 % 1024) as u16;
    for (&off, &w) in offsets.iter().zip(which) {
        let (pci, n_rb, ports, plmn, tac, cell_id, band, tdd) = match w {
            // made-up identities (eNodeB 4660, 74565, 11259, 30583); the TDD cell in configuration 2
            0 => (405u16, 50usize, 2usize, ("260", "03"), 1111u16, (4660u32 << 8) | 1, 20u16, None),
            1 => (406, 50, 2, ("260", "02"), 2222, (74565 << 8) | 2, 20, None),
            3 => (77, 50, 2, ("260", "06"), 4444, (30583 << 8) | 4, 38, Some(2u8)),
            _ => (204, 75, 4, ("260", "06"), 3333, (11259 << 8) | 3, 3, None),
        };
        // the first one tests its warnings
        let warnings = if w == 0 { vec![warning::sib12(0x111C, 0x4010, 0x01, 0, 1, &warning::message("SDRetriever demo: a test of public warnings, no danger."))] } else { Vec::new() };
        let sib1 = sib1_bits_warning(&[plmn], tac, cell_id, band, tdd.map(|t| (t, 7)), (w == 0).then_some(12));
        let c = Cell { pci, n_rb, ports, sfn0, sib1, use_1c: w == 1, tdd, warnings };
        let (x, fs_c) = downlink(&c, ms, 0.0, seed as u64 + w as u64);
        let g = crate::filter::resample_poly(&x, fs.round() as usize, fs_c.round() as usize);
        let mut g = g[..n.min(g.len())].to_vec();
        crate::fm::Mixer::new(-off, fs).process(&mut g);
        for (s, v) in sum.iter_mut().zip(&g) {
            *s += v;
        }
    }
    // about 14 dB over the noise, as a strong carrier really comes in (a cleaner one makes the other PSS roots
    // show up as cells of their own)
    let rms = (sum.iter().map(|v| v.norm_sqr()).sum::<f32>() / n.max(1) as f32).sqrt().max(1e-9);
    let k = 0.16 / rms;
    let mut x = seed as u64 | 1;
    let mut noise = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        ((x >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.08
    };
    sum.iter()
        .flat_map(|v| {
            let (re, im) = (v.re * k + noise(), v.im * k + noise());
            [(re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]
        })
        .collect()
}

/// The demo's 5G synchronisation blocks, on points of the raster near the middle of their carriers.
const NR_DEMO_HZ: [f64; 2] = [648.0 * 1.2e6 + 150e3, 3e9 + 451.0 * 1.44e6];

/// The demo's 5G cells (0: 778 MHz, 10 MHz wide; 1: 3650 MHz, 20 MHz wide) as cs8 at `fs` around `center_hz`, from
/// frame `t0 · 100` on.
#[wasm_bindgen]
pub fn synth_nr(fs: f64, center_hz: f64, which: u32, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    use crate::nr::synth::{Identity, Tx};
    let sfn = ((t0 * 100.0) as u64 % 1024) as u16;
    // made-up identities, the networks of the demo's LTE
    let who = |mnc: &'static str, tac: u32, cell_id: u64, band: u16| Some(Identity { plmns: vec![("260", mnc)], tac, cell_id, band });
    let mut tx = if which == 0 {
        Tx { pci: 217, scs_khz: 15, n_rb: 52, ssb_hz: 0.0, sfn, coreset0: 1, search0: 4, k_ssb: 6, beam: 0, sib1: who("03", 11111, 4660 << 14 | 1, 28), mcs: 4, interleaved: false, load: 0.5 }
    } else {
        Tx { pci: 512, scs_khz: 30, n_rb: 51, ssb_hz: 0.0, sfn, coreset0: 13, search0: 0, k_ssb: 4, beam: 2, sib1: who("02", 22222, 74565 << 14 | 5, 78), mcs: 4, interleaved: true, load: 0.5 }
    };
    tx.ssb_hz = NR_DEMO_HZ[which.min(1) as usize];
    let frames = (seconds * 100.0).ceil() as usize + 1;
    let (x, rate) = tx.downlink(frames, 0.0, seed as u64 + 1);
    let mut g = crate::filter::resample_poly(&x, fs.round() as usize / 1000, rate.round() as usize / 1000);
    crate::fm::Mixer::new(center_hz - tx.center_hz(), fs).process(&mut g);
    let mut rng = seed as u64 | 1;
    let mut noise = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        ((rng >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.08
    };
    let n = (seconds * fs) as usize;
    (0..n)
        .flat_map(|i| {
            let v = g.get(i).copied().unwrap_or_default() * 0.16;
            [((v.re + noise()) * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, ((v.im + noise()) * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]
        })
        .collect()
}

/// DMR on one channel (`offset_hz` from the tuned frequency): IQ in; bursts, calls and colour codes out.
#[wasm_bindgen]
pub struct DmrListener {
    inner: crate::dmr::Listener,
}

#[wasm_bindgen]
impl DmrListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { inner: crate::dmr::Listener::new(fs, offset_hz) }
    }

    /// New samples; returns how many bursts they completed.
    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The last bursts, oldest first.
    pub fn recent(&self) -> Result<JsValue, JsValue> {
        self.inner.recent.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo repeater (two calls, colour code 1) as cs8 at `fs`, `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_dmr(fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::dmr::synth_capture(seconds, fs, offset_hz, 0.03, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// The other digital voice modes on one channel (D-STAR, YSF, P25, NXDN, dPMR, M17): IQ in, who talks to whom out.
#[wasm_bindgen]
pub struct VoiceListener {
    inner: crate::voice::Listener,
}

#[wasm_bindgen]
impl VoiceListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { inner: crate::voice::Listener::new(fs, offset_hz) }
    }

    /// New samples; returns how many frames they completed.
    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// One transmission in a digital voice mode ("NXDN", "dPMR", "M17", "P25"…) as cs8 at `fs`, `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_voice(mode: &str, fs: f64, offset_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::voice::synth_capture_of(mode, seconds, fs, offset_hz, 0.03, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// Radiosondes (RS41, DFM, M10, M20) and amateurs' balloons (Horus, Wenet) on one channel: IQ in, sondes (position, height,
/// climb, trail, landing guess) and the balloons' pictures out.
#[wasm_bindgen]
pub struct SondeListener {
    inner: crate::sonde::Listener,
}

#[wasm_bindgen]
impl SondeListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { inner: crate::sonde::Listener::new(fs, offset_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn frames(&self) -> f64 {
        self.inner.frames as f64
    }

    /// The kind of a sonde that is heard but has not said its serial number yet.
    pub fn unnamed(&self) -> Option<String> {
        self.inner.unnamed().map(str::to_string)
    }

    pub fn sondes(&self) -> Result<JsValue, JsValue> {
        self.inner.sondes.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The pictures of a balloon, the one that is coming last.
    pub fn pictures(&self) -> Result<JsValue, JsValue> {
        self.inner.wenet.album.about().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The picture with this id as RGBA, as wide as `pictures` says; nothing where it hasn't come yet. Empty for one that is
    /// there no more.
    pub fn picture(&self, id: u32) -> Vec<u8> {
        self.inner.wenet.album.rgba(id).unwrap_or_default()
    }
}

/// The picture and the sound of analogue video, live (`picture.rs`): broadcast TV, consoles, cameras and drones.
#[wasm_bindgen]
pub struct PictureListener {
    inner: crate::picture::Listener,
    meta: Vec<f64>,
}

#[wasm_bindgen]
impl PictureListener {
    /// Video `offset_hz` from the centre of a stream at `fs`, about `width_hz` wide.
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64, width_hz: f64) -> Self {
        Self { inner: crate::picture::Listener::new(fs, offset_hz, width_hz), meta: Vec::new() }
    }

    /// The next samples; how many pictures wait to be taken.
    pub fn push(&mut self, cs8: &[u8]) -> usize {
        self.inner.push(cs8);
        self.inner.pictures.len()
    }

    /// `samples` of the stream were left out.
    pub fn skip(&mut self, samples: f64) {
        self.inner.skip(samples as u64);
    }

    /// The oldest picture waiting, as RGBA; `picture_meta` then tells about it.
    pub fn picture(&mut self) -> Option<Vec<u8>> {
        let p = self.inner.pictures.pop_front()?;
        self.meta = vec![crate::picture::WIDTH as f64, p.height as f64, p.at_s];
        Some(p.rgba)
    }

    /// Of the picture last taken: its width and height, and when it began in the stream, s.
    pub fn picture_meta(&self) -> Vec<f64> {
        self.meta.clone()
    }

    /// The sound since it was last taken, ±1 in one channel at `sound_rate`.
    pub fn sound(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.inner.sound)
    }

    pub fn sound_rate(&self) -> f64 {
        self.inner.sound_rate()
    }

    /// When the sound that `sound` is about to give began in the stream, s: the pictures go by the same clock.
    pub fn sound_at(&self) -> f64 {
        self.inner.sound_at_s()
    }

    pub fn status(&self) -> Result<JsValue, JsValue> {
        self.inner.status().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's analogue transmitters, which keep sending: a TV channel with a test card, or a drone's camera.
#[wasm_bindgen]
pub struct PictureTransmitter {
    inner: crate::picture::synth::Transmitter,
}

#[wasm_bindgen]
impl PictureTransmitter {
    /// `offset_hz`: the vision carrier's, or the middle of the camera's signal, from the centre of a stream at `fs`.
    #[wasm_bindgen(constructor)]
    pub fn new(camera: bool, fs: f64, offset_hz: f64) -> Self {
        use crate::picture::synth::Transmitter;
        Self { inner: if camera { Transmitter::drone(fs, offset_hz, 6e6) } else { Transmitter::card(fs, offset_hz) } }
    }

    /// The next `samples` as cs8.
    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        self.inner.next(samples)
    }
}

/// The pictures of a Meteor-M pass, followed as it comes.
#[wasm_bindgen]
pub struct MeteorListener {
    inner: crate::meteor::Listener,
}

#[wasm_bindgen]
impl MeteorListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { inner: crate::meteor::Listener::new(fs, offset_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8))
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The picture so far as RGBA, `1568 / scale` pixels across (`scale` divides 8); empty before its first strip.
    pub fn picture(&self, scale: u32) -> Vec<u8> {
        self.inner.scanner.composite(scale as usize).map_or(Vec::new(), |c| c.rgba)
    }
}

/// The demo's Meteor, which keeps sending: the next `seconds` of it as cs8 at `fs`, `offset_hz` from the centre.
#[wasm_bindgen]
pub struct MeteorTransmitter {
    inner: crate::meteor::Transmitter,
    fs: f64,
}

#[wasm_bindgen]
impl MeteorTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64, seed: u32) -> Self {
        // 16 dB in the channel: the power of the shaped symbols at 0.3, 108 kHz wide, noise uniform in each part
        let noise = (6.0 * 0.09 / 8.0 / 10f64.powf(1.6) * fs / 108e3).sqrt() as f32;
        Self { inner: crate::meteor::Transmitter::new(fs, offset_hz, noise, seed as u64), fs }
    }

    pub fn next(&mut self, seconds: f64) -> Vec<u8> {
        let q = |v: f32| (v * 128.0).round().clamp(-127.0, 127.0) as i8 as u8;
        self.inner.next((seconds * self.fs) as usize).iter().flat_map(|v| [q(v.re), q(v.im)]).collect()
    }
}

/// A geostationary weather satellite (GOES HRIT, Elektro-L, GK-2A), followed as it comes: its pictures, texts and files.
#[wasm_bindgen]
pub struct GeosatListener {
    inner: crate::geosat::Listener,
}

#[wasm_bindgen]
impl GeosatListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self { inner: crate::geosat::Listener::new(fs, offset_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8))
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The picture with this id in shades of grey, as wide as its summary says; empty for one that is there no more.
    pub fn picture(&self, id: u32) -> Vec<u8> {
        self.inner.files.pictures.iter().find(|p| p.id == id).map_or(Vec::new(), |p| p.grey().to_vec())
    }
}

/// The demo's GOES, which keeps sending: the next `seconds` of it as cs8 at `fs`, `offset_hz` from the centre.
#[wasm_bindgen]
pub struct GeosatTransmitter {
    inner: crate::geosat::Transmitter,
    fs: f64,
}

#[wasm_bindgen]
impl GeosatTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64, seed: u32) -> Self {
        let mut inner = crate::geosat::Transmitter::new(crate::geosat::Sender::Goes, fs, offset_hz, 0.12, seed as u64);
        // small enough to see one through
        (inner.disk, inner.sector) = (1000, 500);
        Self { inner, fs }
    }

    pub fn next(&mut self, seconds: f64) -> Vec<u8> {
        to_cs8(&self.inner.next((seconds * self.fs) as usize))
    }
}

/// The demo sonde near (lat, lon), `t0` s after launch, as cs8 at `fs`, `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_rs41(fs: f64, offset_hz: f64, t0: f64, seconds: f64, lat: f64, lon: f64, seed: u32) -> Vec<u8> {
    crate::rs41::synth_capture(lat, lon, t0, seconds, fs, offset_hz, 0.03, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// The same for the demo's DFM-09.
#[wasm_bindgen]
pub fn synth_dfm(fs: f64, offset_hz: f64, t0: f64, seconds: f64, lat: f64, lon: f64, seed: u32) -> Vec<u8> {
    crate::dfm::synth_capture(lat, lon, t0, seconds, fs, offset_hz, 0.03, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// The same for the demo's balloon with a camera.
#[wasm_bindgen]
pub fn synth_wenet(fs: f64, offset_hz: f64, t0: f64, seconds: f64, lat: f64, lon: f64, seed: u32) -> Vec<u8> {
    to_cs8(&crate::wenet::synth_capture(lat, lon, t0, seconds, fs, offset_hz, 0.03, seed as u64))
}

/// The same for the demo's radio amateurs' balloon.
#[wasm_bindgen]
pub fn synth_horus(fs: f64, offset_hz: f64, t0: f64, seconds: f64, lat: f64, lon: f64, seed: u32) -> Vec<u8> {
    to_cs8(&crate::horus::synth_capture(lat, lon, t0, seconds, fs, offset_hz, 0.03, seed as u64))
}

/// VDL Mode 2 on several channels of one stream (`offsets`, Hz from the tuned frequency): aircraft, ground stations
/// and ACARS messages.
#[wasm_bindgen]
pub struct Vdl2Listener {
    inner: crate::vdl2::Listener,
}

#[wasm_bindgen]
impl Vdl2Listener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offsets: &[f64]) -> Self {
        Self { inner: crate::vdl2::Listener::new(fs, offsets) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's VDL2 traffic (a burst every 0.7 s), `t0` s in, as cs8 at `fs`, the channel `offset_hz` from the centre.
#[wasm_bindgen]
pub fn synth_vdl2(fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    crate::vdl2::synth_capture(&crate::vdl2::demo_bursts(t0, seconds), seconds, fs, offset_hz, 150.0, 0.03, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// ACARS on every 25 kHz channel of a stream: aircraft and their messages. `fs` a multiple of 25 kHz.
#[wasm_bindgen]
pub struct AcarsListener {
    inner: crate::acars::Listener,
}

#[wasm_bindgen]
impl AcarsListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { inner: crate::acars::Listener::new(fs, center_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's ACARS traffic (a message every 1.1 s, on 131.525 and 131.725 MHz in turn), `t0` s in, as cs8 at `fs`
/// around `center_hz`.
#[wasm_bindgen]
pub fn synth_acars(fs: f64, center_hz: f64, t0: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let sent = crate::acars::demo_messages(t0, seconds, [131.525e6 - center_hz, 131.725e6 - center_hz]);
    crate::acars::synth_capture(&sent, seconds, fs, 180.0, 0.03, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

/// HFDL on every channel of a stream of short waves: the stations and the aircraft that talk to them.
#[wasm_bindgen]
pub struct HfdlListener {
    inner: crate::hfdl::Listener,
}

#[wasm_bindgen]
impl HfdlListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { inner: crate::hfdl::Listener::new(fs, center_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The `turn`-th four seconds of the demo's HFDL as cs8 at `fs` around 8.96 MHz.
#[wasm_bindgen]
pub fn synth_hfdl(fs: f64, turn: u32) -> Vec<u8> {
    to_cs8(&crate::hfdl::demo(turn, fs))
}

/// Inmarsat Classic Aero on every channel of a stream around 1545 MHz: the satellite, its stations and the aircraft that
/// they send messages to.
#[wasm_bindgen]
pub struct AeroListener {
    inner: crate::aero::Listener,
}

#[wasm_bindgen]
impl AeroListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { inner: crate::aero::Listener::new(fs, center_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's satellite as cs8 at `fs` around 1545.11 MHz.
#[wasm_bindgen]
pub struct AeroTransmitter {
    inner: crate::aero::Transmitter,
}

#[wasm_bindgen]
impl AeroTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64) -> AeroTransmitter {
        AeroTransmitter { inner: crate::aero::Transmitter::demo(fs) }
    }

    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        to_cs8(&self.inner.next(samples))
    }
}

/// The time signals of long waves in a stream: DCF77, MSF, JJY, WWVB, ALS162 and e-CzasPL.
#[wasm_bindgen]
pub struct TimecodeListener {
    inner: crate::timecode::Listener,
}

#[wasm_bindgen]
impl TimecodeListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { inner: crate::timecode::Listener::new(fs, center_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's time signals from `start_s` (seconds since 1970 UTC), as cs8 at `fs` around 187 kHz.
#[wasm_bindgen]
pub fn synth_timecode(fs: f64, start_s: f64, seconds: f64) -> Vec<u8> {
    to_cs8(&crate::timecode::demo(start_s, seconds, fs, start_s as u64))
}

/// NAVTEX, and the channels of maritime safety information on short waves, whichever are in a stream.
#[wasm_bindgen]
pub struct NavtexListener {
    inner: crate::navtex::Listener,
}

#[wasm_bindgen]
impl NavtexListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { inner: crate::navtex::Listener::new(fs, center_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's NAVTEX from `start_s`, a whole second, as cs8 at `fs` around 504 kHz.
#[wasm_bindgen]
pub fn synth_navtex(fs: f64, start_s: f64, seconds: f64) -> Vec<u8> {
    to_cs8(&crate::navtex::demo(start_s, seconds, fs))
}

/// The calls of ships (DSC) on every channel for them in a stream: medium and short waves, and VHF channel 70.
#[wasm_bindgen]
pub struct DscListener {
    inner: crate::dsc_live::Listener,
}

#[wasm_bindgen]
impl DscListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { inner: crate::dsc_live::Listener::new(fs, center_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// SafetyNET from Inmarsat's satellites, on whichever of its common channels are in a stream.
#[wasm_bindgen]
pub struct SafetynetListener {
    inner: crate::inmarsat::Listener,
}

#[wasm_bindgen]
impl SafetynetListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { inner: crate::inmarsat::Listener::new(fs, center_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's calls of ships around `center_hz` from `start_s`, a whole second, as cs8 at `fs`.
#[wasm_bindgen]
pub fn synth_dsc_calls(fs: f64, center_hz: f64, start_s: f64, seconds: f64) -> Vec<u8> {
    to_cs8(&crate::dsc_live::demo(start_s, seconds, fs, center_hz))
}

/// The demo's satellite from `start_s`, as cs8 at `fs` around its channel.
#[wasm_bindgen]
pub fn synth_safetynet(fs: f64, start_s: f64, seconds: f64) -> Vec<u8> {
    to_cs8(&crate::inmarsat::demo(start_s, seconds, fs))
}

/// Weather charts that stations on short waves send (radiofax), on those of `channels_hz` that are in a stream.
#[wasm_bindgen]
pub struct FaxListener {
    inner: crate::fax::Listener,
}

#[wasm_bindgen]
impl FaxListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64, channels_hz: &[f64]) -> Self {
        Self { inner: crate::fax::Listener::new(fs, center_hz, channels_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.inner.push(&cs8_to_complex(cs8));
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The chart with this id in shades of grey, as wide as its summary says; empty for one that is there no more.
    pub fn picture(&mut self, id: u32) -> Vec<u8> {
        self.inner.image(id).unwrap_or_default()
    }
}

/// The demo's station on 7880 kHz, as cs8 at `fs` around it: a chart, and the same again after a pause.
#[wasm_bindgen]
pub struct FaxTransmitter {
    inner: crate::fax::Transmitter,
    noise: crate::voice::Lcg,
}

#[wasm_bindgen]
impl FaxTransmitter {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64) -> Self {
        Self { inner: crate::fax::Transmitter::new(crate::fax::DEMO, fs, 60.0, 0.0), noise: crate::voice::Lcg(5) }
    }

    pub fn next(&mut self, seconds: f64) -> Vec<u8> {
        let mut x = self.inner.next(seconds);
        x.iter_mut().for_each(|v| *v = *v * 0.5 + Complex32::new(0.12 * self.noise.next(), 0.12 * self.noise.next()));
        to_cs8(&x)
    }
}

/// Radio amateurs in FT8, FT4, JS8 and WSPR, on every channel of each that a stream holds.
#[wasm_bindgen]
pub struct HamsListener {
    inner: crate::hams::Listener,
}

#[wasm_bindgen]
impl HamsListener {
    #[wasm_bindgen(constructor)]
    /// `even_minute_in`: how many seconds after the beginning of the stream the computer's clock is at an even minute.
    pub fn new(fs: f64, center_hz: f64, even_minute_in: f64) -> Self {
        let mut inner = crate::hams::Listener::new(fs, center_hz);
        inner.even_minute_in(even_minute_in);
        Self { inner }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's radio amateurs on 20 m from `start_s`, as cs8 at `fs` around 14.085 MHz.
#[wasm_bindgen]
pub fn synth_hams(fs: f64, start_s: f64, seconds: f64) -> Vec<u8> {
    to_cs8(&crate::hams::demo(start_s, seconds, fs))
}

/// Pictures sent as sound (SSTV), on every channel for them that a stream has and on one more in FM.
#[wasm_bindgen]
pub struct SstvListener {
    inner: crate::sstv::Listener,
}

#[wasm_bindgen]
impl SstvListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64, more_hz: Option<f64>) -> Self {
        Self { inner: crate::sstv::Listener::new(fs, center_hz, more_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.inner.push(&cs8_to_complex(cs8));
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The rows of a picture received so far, RGBA; empty when it is gone.
    pub fn picture(&self, id: u32) -> Vec<u8> {
        self.inner.picture(id).unwrap_or_default()
    }
}

/// The demo's sender of a picture in FM: `mode`, which says how large `rgb` is, again every `every_s`.
#[wasm_bindgen]
pub struct SstvDemo {
    inner: crate::sstv::Transmitter,
    seed: u64,
}

#[wasm_bindgen]
impl SstvDemo {
    #[wasm_bindgen(constructor)]
    pub fn new(mode: &str, rgb: Vec<u8>, fs: f64, offset_hz: f64, wait_s: f64, every_s: f64) -> Self {
        let sender = crate::sstv::Sender::new(crate::sstv::mode_of(mode).unwrap(), rgb, 1.0002);
        Self { inner: crate::sstv::Transmitter::new(sender, crate::sstv::Way::Fm, fs, offset_hz, wait_s, every_s), seed: 1 }
    }

    /// The next samples, cs8.
    pub fn next(&mut self, n: usize) -> Vec<u8> {
        let mut x = self.inner.next(n);
        self.seed += 1;
        let mut g = crate::voice::Lcg(self.seed);
        x.iter_mut().for_each(|v| *v = *v * 0.5 + Complex32::new(0.15 * g.next(), 0.15 * g.next()));
        to_cs8(&x)
    }
}

/// Distress beacons on 406 MHz, their whole band, from a stream tuned to `center_hz`.
#[wasm_bindgen]
pub struct SarsatListener {
    inner: crate::sarsat::Listener,
}

#[wasm_bindgen]
impl SarsatListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { inner: crate::sarsat::Listener::new(fs, center_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.inner.push(&cs8_to_complex(cs8));
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's distress beacons from `start_s`, as cs8 at `fs` around `center_hz`; one of them says it is at (lat, lon).
#[wasm_bindgen]
pub fn synth_sarsat(fs: f64, center_hz: f64, start_s: f64, seconds: f64, lat: f64, lon: f64) -> Vec<u8> {
    let mut g = crate::voice::Lcg(start_s as u64 + 1);
    let mut x: Vec<Complex32> = (0..(seconds * fs) as usize).map(|_| Complex32::new(0.04 * g.next(), 0.04 * g.next())).collect();
    crate::sarsat::add_demo(&mut x, fs, center_hz, (start_s * fs) as u64, (lat, lon));
    to_cs8(&x)
}

/// The demo's platforms of Argos, as cs8 at `fs` around `center_hz`.
#[wasm_bindgen]
pub fn synth_argos(fs: f64, center_hz: f64, seconds: f64, seed: u32) -> Vec<u8> {
    let mut x = noise((seconds * fs) as usize, 0.03, seed);
    crate::argos::add_demo(&mut x, fs, center_hz);
    to_cs8(&x)
}

/// Meteors by the echoes of a carrier at `hz`, from a stream tuned to `center_hz`.
#[wasm_bindgen]
pub struct TrailsListener {
    inner: crate::trails::Listener,
}

#[wasm_bindgen]
impl TrailsListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64, hz: f64) -> Self {
        Self { inner: crate::trails::Listener::new(fs, center_hz, hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) {
        self.inner.push(&cs8_to_complex(cs8));
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    /// An echo is on the air right now.
    pub fn hearing(&self) -> bool {
        self.inner.hearing()
    }

    /// Echoes since the last time, and those given before that turned out to be none.
    pub fn news(&mut self) -> Result<JsValue, JsValue> {
        self.inner.take().serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Columns of the spectrum since the last time, from the lowest frequency up (trails.rs: ROWS, COLUMN_S).
    pub fn strip(&mut self) -> Vec<u8> {
        self.inner.strip()
    }
}

/// The demo's meteor shower from `start_s`, as cs8 at `fs` around `center_hz`: echoes of a carrier at `hz`.
#[wasm_bindgen]
pub fn synth_trails(fs: f64, center_hz: f64, hz: f64, start_s: f64, seconds: f64) -> Vec<u8> {
    let mut g = crate::voice::Lcg(start_s as u64 + 1);
    let mut x: Vec<Complex32> = (0..(seconds * fs) as usize).map(|_| Complex32::new(0.05 * g.next(), 0.05 * g.next())).collect();
    // what began in the ten seconds before may still last
    let tens = (start_s / 10.0) as u64;
    for m in (tens.saturating_sub(1)..=((start_s + seconds) / 10.0) as u64).flat_map(crate::trails::demo) {
        crate::trails::add(&mut x, fs, hz - center_hz, start_s, &m);
    }
    to_cs8(&x)
}

/// AIS on both its channels, from a stream tuned to `center_hz`: ships, shore stations and buoys.
#[wasm_bindgen]
pub struct AisListener {
    inner: crate::ais::Listener,
}

#[wasm_bindgen]
impl AisListener {
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { inner: crate::ais::Listener::new(fs, center_hz) }
    }

    pub fn push(&mut self, cs8: &[u8]) -> u32 {
        self.inner.push(&cs8_to_complex(cs8)) as u32
    }

    pub fn seconds(&self) -> f64 {
        self.inner.seconds()
    }

    pub fn summary(&self) -> Result<JsValue, JsValue> {
        self.inner.summary.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// The demo's ships around (lat, lon), a message a second, `t0` s in, as cs8 at `fs` around `center_hz`.
#[wasm_bindgen]
pub fn synth_ais(fs: f64, center_hz: f64, t0: f64, seconds: f64, lat: f64, lon: f64, seed: u32) -> Vec<u8> {
    crate::ais::synth_capture(&crate::ais::demo_messages(lat, lon, t0, seconds), seconds, fs, center_hz, 400.0, 0.03, seed as u64)
        .iter()
        .flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8])
        .collect()
}

#[cfg(test)]
mod nr_demo_tests {
    use super::*;

    #[test]
    fn demo_cells_are_read_from_wide_captures() {
        for (which, center, plmn) in [(0, 778e6, "03"), (1, 3650e6, "02")] {
            let iq = cs8_to_complex(&synth_nr(20e6, center, which, 3.0, 0.08, 9));
            let cells = crate::nr::cells(&iq, 20e6, center, -9.5e6, 9.5e6);
            let sib = cells.first().and_then(|c| c.sib1.as_ref()).expect("SIB1");
            assert_eq!((cells.len(), sib.plmns[0].mnc.as_str()), (1, plmn), "{cells:?}");
            let carrier = sib.carrier.as_ref().expect("carrier");
            assert!((carrier.center_hz - center).abs() < 0.8e6, "{carrier:?}");
        }
    }
}

#[cfg(test)]
mod lte_demo_tests {
    use super::*;

    #[test]
    fn demo_cells_are_read_from_a_wide_capture() {
        // the demo's 800 MHz pair in one 20 MS/s capture centred between them, as the recognition plans it
        let cs8 = synth_lte(20e6, &[-5e6, 5e6], &[0, 1], 3.0, 0.08, 9);
        let iq = cs8_to_complex(&cs8);
        let carriers = crate::lte::carriers_in(&iq, 20e6, 806e6, -10e6, 10e6);
        let mut found = Vec::new();
        for c in &carriers {
            let Some(best) = c.cells.first() else { continue };
            let info = crate::lte_cell::read(&iq, 20e6, c.freq_hz - 806e6, Some(best.pci), Some(best.tdd)).expect("cell");
            found.push((info.pci, info.sib1.map(|s| s.plmns[0].mnc.clone())));
        }
        found.sort();
        assert_eq!(found, vec![(405, Some("03".into())), (406, Some("02".into()))], "{carriers:?}");
        let pcis: Vec<u16> = carriers.iter().flat_map(|c| c.cells.iter().map(|x| x.pci)).collect();
        assert_eq!(pcis.len(), 2, "no ghost cells from the other PSS roots: {pcis:?}");
    }

    #[test]
    fn the_demo_tdd_cell_is_read_from_a_wide_capture() {
        let cs8 = synth_lte(20e6, &[1.2e6], &[3], 3.0, 0.08, 9);
        let iq = cs8_to_complex(&cs8);
        let carriers = crate::lte::carriers_in(&iq, 20e6, 2595e6, -10e6, 10e6);
        let c = carriers.first().expect("carrier");
        assert!(c.tdd, "{carriers:?}");
        let best = c.cells.first().expect("cell");
        let info = crate::lte_cell::read(&iq, 20e6, c.freq_hz - 2595e6, Some(best.pci), Some(best.tdd)).expect("cell");
        let sib1 = info.sib1.expect("SIB1");
        assert_eq!((info.pci, sib1.tdd.map(|t| t.subframe_assignment)), (77, Some(2)));
    }
}

#[cfg(test)]
mod tv_tests {
    use super::*;

    #[test]
    fn the_demo_dvbt_multiplex_is_read_from_its_tps() {
        let iq = cs8_to_complex(&synth_dvbt(0.0, 0.5, 7));
        let m = multiplex(&iq, 64e6 / 7.0, 666e6).expect("multiplex");
        assert_eq!(m.classification.class, "dvbt", "{:?}", m.classification);
        let r = m.dvbt.expect("TPS");
        assert_eq!((r.mode.as_str(), r.constellation.as_str(), r.cell_id), ("8K", "64-QAM", Some(0x0E21)), "{r:?}");
        let c = r.cells.as_ref().expect("cells");
        assert!(c.modulation == "qam64" && c.mer_db > 20.0, "{} {}", c.modulation, c.mer_db);
        // the data down to the names of the services
        let d = r.data.expect("data");
        let names: Vec<_> = d.ts.services.iter().filter_map(|s| s.name.as_deref()).collect();
        assert_eq!(names, ["Demo One", "Demo Kids", "Demo FM"], "{d:?}");
        assert!(m.classification.evidence.iter().any(|e| e.key == "dvbt_packets"), "{:?}", m.classification);
    }

    /// The same from a radio that gives the transport stream itself, in transfers that end anywhere.
    #[test]
    fn a_programme_out_of_a_transport_stream() {
        let demo = |name: &str| std::fs::read(format!("{}/../app/public/demo/{name}", env!("CARGO_MANIFEST_DIR"))).expect("the demo's clips");
        let mut air = TvDemo::new("dvbt", 666e6, 0, &demo("tv-dvbt-video.bin"), &demo("tv-dvbt-mp2.bin"), 3);
        let mut whole = crate::tv_live::Slicer::new(crate::tv_live::System::Dvbt, 64e6 / 7.0);
        let mut decoder = crate::tv_live::StretchDecoder::new(crate::tv_live::System::Dvbt, 64e6 / 7.0);
        let mut joined = crate::tv_live::Joined::new(crate::tv_live::System::Dvbt);
        let mut stream = Vec::new();
        for _ in 0..260 {
            whole.push(&air.next(65_536));
            while let Some((cut, at)) = whole.take() {
                let s = decoder.decode(&cut).expect("a stretch");
                stream.extend(joined.push(at, &s).flatten().copied());
            }
        }
        let mut watch = TvWatch::of_packets();
        watch.select(0x0301);
        let mut units = 0;
        for (i, b) in stream.chunks(131_072).enumerate() {
            watch.push_packets(b, if i == 0 { f32::NAN } else { 22.5 });
            units += watch.take_units().len();
        }
        assert!(units > 10_000 && watch.codec().is_some_and(|c| c.starts_with("avc1.")), "{units} {:?}", watch.codec());
        assert_eq!((watch.lost, watch.mer_db), (0, Some(22.5)));
        assert!(watch.frames as usize >= stream.len() / 188 - 1);
    }

    /// The way from the air to the screen that the app's workers take together.
    #[test]
    fn the_demo_dvbt_programmes_are_watched_live() {
        let demo = |name: &str| std::fs::read(format!("{}/../app/public/demo/{name}", env!("CARGO_MANIFEST_DIR"))).expect("the demo's clips");
        let fs = 64e6 / 7.0;
        let mut air = TvDemo::new("dvbt", 666e6, 0, &demo("tv-dvbt-video.bin"), &demo("tv-dvbt-mp2.bin"), 3);
        let (mut cutter, mut frames, mut watch) = (TvCutter::new("dvbt", fs), TvFrames::new("dvbt", fs), TvWatch::new("dvbt"));
        let mut pictures = TvPictures::new("mpeg2");
        let mut shown = Vec::new();
        // the programme in H.264 first, then the one in MPEG-2, which is decoded here
        watch.select(0x0301);
        for n in 0..520 {
            if n == 200 {
                assert!(watch.codec().is_some_and(|c| c.starts_with("avc1.")) && watch.interlaced());
                watch.select(0x0302);
            }
            cutter.push(&air.next(65_536));
            while let Some(cut) = cutter.take() {
                let meta = cutter.meta();
                let frame = frames.frame(&cut, &meta);
                assert!(!frame.is_empty());
                watch.push(&frame, meta[0]);
                let (units, coded) = (watch.take_units(), watch.take_coded());
                let units_meta = watch.unit_meta();
                assert_eq!(units_meta.chunks(3).map(|m| m[0] as usize).sum::<usize>(), units.len());
                assert_eq!(watch.coded_meta().chunks(2).map(|m| m[0] as usize).sum::<usize>(), coded.len());
                if watch.codec().as_deref() == Some("mpeg2") {
                    let mut at = 0;
                    for m in units_meta.chunks(3) {
                        pictures.push(&units[at..at + m[0] as usize], m[2]);
                        at += m[0] as usize;
                    }
                }
                while let Some(p) = pictures.take() {
                    assert_eq!(p.len(), 352 * 288 * 3 / 2);
                    shown.push(pictures.meta());
                }
            }
        }
        assert!(shown.len() > 10, "{}", shown.len());
        for (a, b) in shown.iter().zip(&shown[1..]) {
            assert_eq!((a[0], a[1], (a[2] * 9.0).round(), b[3] - a[3]), (352.0, 288.0, 16.0, 40_000.0));
        }
        assert_eq!((watch.lost, watch.audio.as_ref().map(|a| (a.kind, a.dropped))), (0, Some(("MPEG audio", 0))));
    }

    #[test]
    fn the_demo_dvbs2_repeater_is_named_and_watched_live() {
        let fs = 4.56e6;
        // the sweep's idea of where it is: a peak somewhere inside, a width a little off
        let out = Identifier::new().identified(&synth_dvbs(fs, 300e3, 1.5, 3), fs, 1280.7e6, &[620e3], &[1.2e6], vec!["e1".into()]);
        let r = out[0].dvbs.as_ref().unwrap_or_else(|| panic!("{:?}", out[0].classification));
        assert_eq!((out[0].classification.class, out[0].classification.family), ("dvbs2", "tv"));
        assert_eq!((r.modulation, r.code_rate, r.roll_off, r.bad), ("QPSK", "3/4", Some(0.25), 0), "{r:?}");
        let services = &r.ts.as_ref().expect("a transport stream").services;
        assert_eq!((services.len(), services[0].name.as_deref()), (1, Some("Demo ATV")));
        assert!((out[0].freq_hz.unwrap() - 1281.0034e6).abs() < 300.0 && (out[0].width_hz.unwrap() - 1.25e6).abs() < 100.0, "{:?}", out[0].freq_hz);

        // a transponder in a capture of 20 MHz, and one in the longer one that follows: no other decoder takes it first
        for (fs, symbol_rate, seconds, modcod) in [(20e6, 12e6, 0.08, 13u8), (8e6, 4.5e6, 0.3, 6)] {
            let source = crate::dvbs::synth::Source::dvbs2(crate::mpeg_ts::synth::Mux::example_dvbt(), &[(modcod, false, true)], 0);
            let air = crate::dvbs::synth::Air { fs, symbol_rate, roll_off: 0.25, offset_hz: 210e3, drift_hz_s: 100.0, ppm: 11.0, snr_db: 14.0, wander: 3.0, inverted: false };
            let iq: Vec<_> = crate::dvbs::synth::Live::new(source, air, 5).next((seconds * fs) as usize).iter().map(|v| v * 0.2).collect();
            let out = Identifier::new().identified(&to_cs8(&iq), fs, 1_462e6, &[0.0], &[1.2 * symbol_rate], vec!["e1".into()]);
            assert_eq!(out[0].classification.class, "dvbs2", "{symbol_rate}: {:?}", out[0].classification);
        }

        let demo = |name: &str| std::fs::read(format!("{}/../app/public/demo/{name}", env!("CARGO_MANIFEST_DIR"))).expect("the demo's clips");
        let (system, fs) = ("dvbs:1000000", 2.4e6);
        let mut air = TvDemo::new(system, 1281e6, 0, &demo("tv-dvbt-video.bin"), &demo("tv-dvbt-mp2.bin"), 3);
        let (mut cutter, mut frames, mut watch) = (TvCutter::new(system, fs), TvFrames::new(system, fs), TvWatch::new(system));
        watch.select(1);
        let (mut units, mut coded) = (0, 0);
        for _ in 0..150 {
            cutter.push(&air.next(65_536));
            while let Some(cut) = cutter.take() {
                let meta = cutter.meta();
                let frame = frames.frame(&cut, &meta);
                assert!(!frame.is_empty());
                watch.push(&frame, meta[0]);
                units += watch.take_units().len();
                coded += watch.take_coded().len();
            }
        }
        // four seconds of the programme
        assert!(units > 60_000 && coded > 30_000 && watch.codec().is_some_and(|c| c.starts_with("avc1.")), "{units} {coded} {:?}", watch.codec());
        assert_eq!((watch.lost, watch.audio.as_ref().map(|a| (a.kind, a.dropped))), (0, Some(("MPEG audio", 0))));
    }

    #[test]
    fn the_demo_dvbt2_multiplexes_are_read_from_their_l1() {
        for (variant, hz) in [(0u8, 554e6), (1, 626e6)] {
            let iq = cs8_to_complex(&synth_dvbt2(hz, variant, 0.0, 7.3, 0.5, 7));
            let m = multiplex(&iq, 64e6 / 7.0, hz).expect("multiplex");
            assert_eq!(m.classification.class, "dvbt2", "{:?}", m.classification);
            let r = m.dvbt2.expect("DVB-T2");
            let l1 = r.l1.expect("L1");
            assert_eq!((l1.plps.len(), l1.frequencies_hz.as_slice()), (1 + variant as usize, &[hz][..]), "{l1:?}");
            assert!(m.classification.evidence.iter().any(|e| e.key == "dvbt2_l1"));
            // the PLPs down to the names of the services
            let d = r.data.expect("PLPs");
            let names: Vec<_> = d.ts.services.iter().filter_map(|s| s.name.as_deref()).collect();
            let want: &[&str] = if variant == 0 { &["Demo 1 HD", "Demo 2 HD", "Demo Sport", "Demo Radio"] } else {
                &["Demo 1 HD", "Demo 2 HD", "Demo Sport", "Demo Radio", "Demo Mobile", "Demo Jazz"]
            };
            assert_eq!(names, want, "{:?}", d.plps);
            assert!(d.plps.iter().all(|p| p.good == p.blocks && p.bad_packets == 0), "{:?}", d.plps);
            // the richest PLP's cells: 256-QAM rotated in the first, 64-QAM in the second
            let c = d.constellation.as_ref().expect("constellation");
            assert!(c.modulation == ["qam256", "qam64"][variant as usize] && c.mer_db > 20.0, "{} {}", c.modulation, c.mer_db);
        }
    }

    #[test]
    fn isdbt_and_atsc_in_6_mhz_channels() {
        let fs = 48e6 / 7.0;
        let p = crate::isdbt::synth::Params { mode: 3, den: 8, partial: true, emergency: false, layers: vec![(1, 1, 3, 1), (3, 2, 2, 12)] };
        let (x, own) = crate::isdbt::synth::signal(&p, 0.6, 3);
        let y = crate::dvbt::synth::received(&x, own, 1_700.0, 6.0, 0.06, 4);
        let iq = crate::filter::resample_poly(&y, 27, 32);
        let m = multiplex(&iq, fs, 593e6).expect("ISDB-T");
        assert_eq!(m.classification.class, "isdbt", "{:?}", m.classification);
        let r = m.isdbt.expect("TMCC");
        assert_eq!(r.layers.len(), 2);
        assert_eq!(r.cells.map(|c| c.modulation), Some("qam64"));

        let iq = crate::atsc_data::synth::signal(fs, 0.5, -2_300.0, 6.0, 0.08, 5);
        let m = multiplex(&iq, fs, 575e6).expect("ATSC");
        assert_eq!(m.classification.class, "atsc", "{:?}", m.classification);
        let r = m.atsc.expect("field syncs");
        assert!(r.fields >= 15);
        assert_eq!(r.levels.map(|c| (c.modulation, c.dims)), Some(("vsb8", 1)));
        let names: Vec<_> = r.data.expect("a transport stream").ts.services.into_iter().filter_map(|s| s.name).collect();
        assert_eq!(names, ["DEMO-HD", "DEMO-FM"]);
    }

    #[test]
    fn atsc_3_by_its_bootstrap() {
        let iq = crate::atsc3::synth::DEMO.received(48e6 / 7.0, 563e6, 250.0, 7.0, 0.1, 0.5, 0.05, 5);
        let m = multiplex(&iq, 48e6 / 7.0, 563e6).expect("ATSC 3.0");
        assert_eq!((m.classification.class, m.classification.family), ("atsc3", "tv"), "{:?}", m.classification);
        assert!(["atsc3_bootstrap", "atsc3_l1"].iter().all(|k| m.classification.evidence.iter().any(|e| e.key == *k)));
        let r = m.atsc3.expect("bootstraps");
        assert_eq!((r.frames, r.frame_ms), (2, Some(200.0)));
        assert!(m.dvbt2.is_none() && m.dvbt.is_none() && m.isdbt.is_none() && m.atsc.is_none() && m.dtmb.is_none());
    }

    #[test]
    fn dtmb_in_an_8_mhz_channel() {
        let fs = 64e6 / 7.0;
        for header in [420, 595, 945] {
            let iq = crate::dvbt::synth::received(&crate::dtmb::synth::signal(header, 0.2, 6), fs, 5_200.0, -8.0, 0.1, 6);
            let m = multiplex(&iq, fs, 658e6).expect("DTMB");
            assert_eq!((m.classification.class, m.classification.family), ("dtmb", "tv"), "{:?}", m.classification);
            assert_eq!(m.dtmb.map(|r| r.header), Some(header));
        }
    }
}

#[cfg(test)]
mod demo_tests {
    use super::*;

    /// Bluetooth LE's extended advertising in captures of 20 MHz: it names what is on a channel of its own and nothing
    /// wider, and its public broadcasts go beside whatever signal the capture was made for.
    #[test]
    fn a_wifi_channel_with_a_broadcast_in_it_is_no_bluetooth() {
        let fs = 20e6;
        let mut cs8 = to_cs8(&noise((fs * 0.5) as usize, 0.01, 9));
        add_ble(&mut cs8, fs, 2411e6, 3.0, 10.0, 20.0);
        let scan = crate::ble::scan(&cs8_to_complex(&cs8), fs, 2411e6);
        let data = scan.iter().map(|p| p.channel).find(|&c| c < 37).expect("a packet on a data channel");
        let at = |hz: f64| hz - 2411e6;
        let offsets = [0.0, at(2402e6), at(crate::ble::channel_hz(data))];
        let out = Identifier::new().identified(&cs8, fs, 2411e6, &offsets, &[18e6, 1e6, 1e6], vec!["wifi".into(), "begins".into(), "goes on".into()]);
        assert!(out[0].classification.class != "ble" && out[0].ble.is_none(), "{:?}", out[0].classification);
        for (o, channel) in [(&out[1], 37), (&out[2], data)] {
            assert_eq!((o.classification.class, o.channel_hz), ("ble", Some(crate::ble::channel_hz(channel))), "{:?}", o.classification);
        }
        let heard: Vec<_> = out.iter().filter_map(|o| o.announced.as_ref()).flat_map(|r| &r.devices).collect();
        assert!(heard.iter().any(|d| d.broadcast.is_some()) && heard.iter().all(|d| d.broadcast.is_some() || d.drone.is_some()), "{heard:?}");
    }

    /// The demo's ninth batch in captures of 1.5 s at the rates the app captures narrow signals with (HackRF, RTL-SDR),
    /// the signal off the centre as the plan puts it.
    #[test]
    fn the_demo_calls_packets_meter_and_squawks_are_read() {
        for fs in [4.56e6, 2.28e6] {
            let iq = cs8_to_complex(&synth_dsc(fs, -300e3, 4.9, 1.5, 3));
            let r = crate::dsc::report(&iq, fs, crate::dsc::CHANNEL_HZ + 300e3).expect("DSC");
            assert_eq!((r.calls.len(), r.calls[0].from.as_str(), r.calls[0].channel), (1, "261999901", Some(72)), "{r:?}");

            let iq = cs8_to_complex(&synth_packet(fs, 250e3, 1.9, 1.5, 4));
            let r = crate::g3ruh::report(&iq, fs, 250e3).expect("packet");
            assert_eq!((r.packets.len(), r.packets[0].source.as_str()), (1, "DEMSAT"), "{r:?}");

            let iq = cs8_to_complex(&synth_mpt1327(fs, 250e3, 1.5, 6));
            let r = crate::mpt1327::report(&iq, fs, 250e3).expect("a trunked network");
            assert_eq!((r.system, r.channels), (4321, vec![112, 118, 121]));

            // where a sweep in steps of 100 kHz may put it
            let cs8 = synth_r09(fs, 250e3, 1.5, 7);
            let o = Identifier::new().identified(&cs8, fs, 152.05e6, &[273e3], &[100e3], vec!["bus".into()]).remove(0);
            assert_eq!((o.classification.class, o.r09.map(|r| r.telegrams.len())), ("r09", Some(4)), "{:?}", o.classification);
            assert!(o.width_hz.is_some_and(|w| (7e3..13e3).contains(&w)), "{:?}", o.width_hz);

            let cs8 = synth_called(fs, 250e3, 1.5, 8);
            let o = Identifier::new().identified(&cs8, fs, 159.1e6, &[250e3], &[12e3], vec!["taxi".into()]).remove(0);
            assert_eq!((o.classification.class, o.nfm.and_then(|r| r.selcall).map(|c| c.system)), ("fm_voice", Some("ZVEI")), "{:?}", o.classification);

            let cs8 = synth_tetrapol(fs, 250e3, 1.7, 1.5, 7);
            let out = Identifier::new().identified(&cs8, fs, 442.35e6, &[250e3], &[12e3], vec!["cell".into()]);
            let (i, r) = (&out[0], out[0].tetrapol.as_ref().expect("a TETRAPOL cell"));
            assert_eq!((i.classification.class, i.channel_hz), ("tetrapol", Some(442.6e6)), "{:?}", i.classification);
            assert_eq!(r.system.as_ref().and_then(|s| s.network), Some(crate::tetrapol::DEMO.network), "{r:?}");

            let mut cs8 = to_cs8(&noise((fs * 1.5) as usize, 0.03, 5));
            add_meter_n(&mut cs8, fs, 169.5e6, 5.8);
            let r = crate::wmbus::report(&cs8_to_complex(&cs8), fs, 169.5e6).expect("meter");
            assert_eq!((r.telegrams.len(), r.telegrams[0].mode, r.telegrams[0].number.as_str()), (1, "N", "20261222"), "{r:?}");
        }
        let iq = cs8_to_complex(&synth_adsb(4.56e6, 0.0, 300.0, 1.5, 52.23, 21.01, 6));
        let r = crate::adsb::report(&iq, 4.56e6, 1090e6, 0.0).expect("ADS-B");
        let codes: Vec<&str> = r.mode_ac.iter().map(|m| m.code.as_str()).collect();
        assert!(codes.contains(&"2615") && codes.contains(&"4231"), "{codes:?}");
    }

    /// A balloon that sends pictures is on a channel far wider than a sonde's.
    #[test]
    fn a_balloon_with_pictures_is_recognised() {
        let fs = 2.28e6;
        let cs8 = synth_wenet(fs, 250e3, 604.8, 1.5, 50.1, 18.5, 5);
        let o = Identifier::new().identified(&cs8, fs, 443.95e6, &[258e3], &[190e3], vec!["balloon".into()]).remove(0);
        let s = o.sonde.as_ref().unwrap_or_else(|| panic!("{:?} {:?}", o.classification, o.features));
        assert_eq!((o.classification.class, s.kind, s.serial.as_str(), s.last.lat.is_some()), ("radiosonde", "Wenet", "DEMO-2", true), "{:?}", o.classification);
    }

    /// A packet of a balloon takes longer than a capture, but its beginning is enough to say that one is there.
    #[test]
    fn a_balloon_is_told_by_the_beginning_of_its_packet() {
        let fs = 2.28e6;
        let cs8 = synth_horus(fs, 250e3, 604.8, 1.5, 50.1, 18.5, 5);
        let o = Identifier::new().identified(&cs8, fs, 437.35e6, &[250.3e3], &[2e3], vec!["balloon".into()]).remove(0);
        assert_eq!((o.classification.class, o.sonde.is_none()), ("radiosonde", true), "{:?}", o.classification);
        assert!(o.classification.evidence.iter().any(|e| e.detail.as_deref() == Some("Horus")), "{:?}", o.classification);
    }

    /// A second and a half of a picture is told from speech, and keeps the frequency of its channel.
    #[test]
    fn a_picture_sent_as_sound_is_no_speech() {
        for (mode, pixels) in [("Martin M2", 320 * 256), ("Robot 36", 320 * 240)] {
            let (fs, centre) = (2.28e6, 145.7e6);
            let rgb = (0..pixels * 3).map(|i| (i / 7) as u8).collect();
            let mut demo = SstvDemo::new(mode, rgb, fs, 100e3, 0.0, 200.0);
            demo.next((fs * 4.0) as usize);
            let out = Identifier::new().identified(&demo.next((fs * 1.5) as usize), fs, centre, &[101e3], &[14e3], vec!["a".into()]);
            let o = &out[0];
            assert_eq!((o.classification.class, o.channel_hz, o.sstv.as_ref().map(|r| r.mode)), ("sstv", Some(145.8e6), Some(mode)), "{:?}", o.classification);
            assert!(o.nfm.is_none());
        }
    }

    /// The demo's two distress beacons, each on its own frequency, and beside targets that aren't theirs.
    #[test]
    fn a_distress_beacon_goes_to_the_nearest_target() {
        let (fs, centre) = (2.28e6, 406.6e6);
        for (start_s, at, test) in [(15.3, 406.031e6, true), (27.3, 406.0372e6, false)] {
            let cs8 = synth_sarsat(fs, centre, start_s, 1.5, 48.5, -30.25);
            let out = Identifier::new().identified(&cs8, fs, centre, &[at + 1e3 - centre, at - 20e3 - centre], &[4e3; 2], vec!["a".into(), "b".into()]);
            let o = &out[0];
            assert_eq!(o.classification.class, "sarsat", "{:?}", o.classification);
            assert!((o.freq_hz.unwrap() - at).abs() < 10.0 && o.nfm.is_none());
            let b = &o.sarsat.as_ref().unwrap().beacons[0].beacon;
            assert_eq!((b.test, b.lat.map(|v| (v - 48.5).abs() < 0.001)), (test, (!test).then_some(true)));
            assert!(out[1].sarsat.is_none(), "{:?}", out[1].classification);
        }
    }

    /// The demo's beacons in the long narrow capture that the app makes of their band, whatever the sweep's bin said.
    #[test]
    fn the_demo_beacons_are_read_in_a_minute_of_their_band() {
        let fs = 125e3;
        let cs8 = synth_sarsat(fs, 406.05e6, 0.0, 54.0, 48.5, -30.25);
        let r = Identifier::new().identified(&cs8, fs, 406.05e6, &[40e3], &[100e3], vec!["e1".into()]);
        assert_eq!((r.len(), r[0].classification.class), (1, "sarsat"), "{:?}", r[0].classification);
        let of = |kind: &str| r[0].sarsat.as_ref().unwrap().beacons.iter().find(|b| b.beacon.kind == Some(kind)).unwrap();
        let (ship, person) = (of("epirb"), of("plb"));
        assert_eq!((ship.beacon.mmsi.as_deref(), ship.beacon.test, person.beacon.test, person.beacon.mid), (Some("261123456"), false, true, 261));
        assert!((ship.hz - 406.0372e6).abs() < 5.0 && (person.hz - 406.031e6).abs() < 5.0);
        assert_eq!((person.beacon.serial, person.beacon.lat), (Some(20_261), None));
    }

    /// The demo's platforms of Argos in the minute that the app takes of their band, and one of them in a short capture.
    #[test]
    fn the_demo_platforms_are_read() {
        let fs = 125e3;
        let of = |cs8: &[u8], fs: f64, centre: f64, at: f64| Identifier::new().identified(cs8, fs, centre, &[at], &[100e3], vec!["e1".into()]).remove(0);
        let o = of(&synth_argos(fs, 401.65e6, 62.0, 3), fs, 401.65e6, 40e3);
        assert_eq!((o.classification.class, o.nfm.is_none()), ("argos", true), "{:?}", o.classification);
        let mut heard: Vec<_> = o.argos.unwrap().platforms.into_iter().map(|p| (p.id, p.bytes, p.bursts)).collect();
        heard.sort();
        assert_eq!(heard, [("3C0D7".into(), 16, 3), ("5A1E0".into(), 32, 4)]);
        let o = of(&synth_argos(2.28e6, 401.3e6, 1.5, 3), 2.28e6, 401.3e6, 350e3);
        assert_eq!((o.classification.class, o.argos.unwrap().platforms.len()), ("argos", 1));
        assert!((o.freq_hz.unwrap() - 401.6482e6).abs() < 5.0);
    }

    #[test]
    fn an_hfdl_burst_goes_to_the_nearest_target() {
        use crate::hfdl::{Path, Sent, synth_capture, squitter};
        let (fs, centre, at) = (2.28e6, 9.2e6, 8.942e6);
        let iq = synth_capture(&[Sent { start_s: 0.4, channel_hz: at, rate: 300, octets: squitter(7) }], Path { noise: 0.05, ..Default::default() }, 3.0, fs, centre, 2);
        let out = Identifier::new().identified(&to_cs8(&iq), fs, centre, &[at + 30e3 - centre, at - 120e3 - centre], &[250e3; 2], vec!["a".into(), "b".into()]);
        assert_eq!((out[0].classification.class, out[0].channel_hz), ("hfdl", Some(at)));
        assert_eq!(out[0].hfdl.as_ref().unwrap().stations[0].name, Some("Shannon"));
        assert!(out[0].constellation().is_some() && out[0].am.is_none());
        assert!(out[1].hfdl.is_none(), "{:?}", out[1].classification);
    }

    /// The demo's DRM station on short wave at the rates the radios that reach it capture narrow signals with
    /// (HackRF, an RTL-SDR, Airspy HF+), the sweep's target beside it and wider; an AM station is not taken for it.
    #[test]
    fn the_demo_drm_station_is_read_and_am_stays_am() {
        let centre = 13.7e6;
        for fs in [4.56e6, 2.28e6, 912e3] {
            let at = 13.81e6;
            let cs8 = synth_drm(fs, at - centre, 1.5, 7);
            let out = Identifier::new().identified(&cs8, fs, centre, &[at + 22e3 - centre], &[60e3], vec!["drm".into()]);
            let r = out[0].drm.as_ref().unwrap_or_else(|| panic!("{fs}: {:?}", out[0].classification));
            assert_eq!(out[0].classification.class, "drm");
            assert_eq!(out[0].channel_hz, Some(at), "{:?}", out[0].freq_hz);
            let labels: Vec<_> = r.services.iter().filter_map(|s| s.label.as_deref()).collect();
            assert_eq!(labels, ["Demo World", "Demo Text"], "{fs}");
            assert_eq!(r.services[0].codec, Some("AAC"), "{fs}");
            assert!(out[0].constellation().is_some());
        }
        // an AM broadcaster 90 kHz from it, 14 dB stronger: each its own when the sweep tells them apart, and the DRM one
        // where one target holds both and its middle is no broadcaster's
        let (fs, drm, am) = (912e3, 13.81e6, 13.72e6);
        let mut x = cs8_to_complex(&synth_drm(fs, drm - centre, 1.5, 8));
        for (a, b) in x.iter_mut().zip(cs8_to_complex(&synth_am_station(fs, am - centre, 1.5, true, 5))) {
            *a = *a * 0.4 + b;
        }
        let cs8 = to_cs8(&x);
        let both = Identifier::new().identified(&cs8, fs, centre, &[am - centre, drm - centre], &[250e3; 2], vec!["am".into(), "drm".into()]);
        assert_eq!([both[0].classification.class, both[1].classification.class], ["am_broadcast", "drm"]);
        assert_eq!([both[0].channel_hz, both[1].channel_hz], [Some(am), Some(drm)]);
        assert!(both[0].drm.is_none());
        let fs = 2.28e6;
        let cs8 = synth_am(fs, 11.9e6 - centre, 1.5, 3);
        let out = Identifier::new().identified(&cs8, fs, centre, &[11.9e6 - centre], &[20e3], vec!["am".into()]);
        assert!(out[0].drm.is_none() && out[0].classification.class != "drm", "{:?}", out[0].classification);
    }

    /// CDR at the edges of an FM station's channel: the station keeps its name and says what is beside it, the bands the
    /// sweep found on their own are CDR, and another station's neighbour is not. CDR alone is found from one of its bands.
    #[test]
    fn cdr_is_read_beside_its_fm_station_and_alone() {
        use crate::cdr::synth::{Path, Station, received};
        let (fs, centre, at) = (2.28e6, 98.4e6, 98.7e6);
        let path = Path { fs, from: 0.4, seconds: 1.5, offset_hz: at - centre + 600.0, ppm: 6.0, snr_db: 40.0 };
        let cdr = received(&Station::default(), path);
        let fm = cs8_to_complex(&synth_fm(fs, 1.5, &[at - centre, -500e3], &[1, 2], 3));
        let x: Vec<Complex32> = cdr.iter().zip(&fm).map(|(c, f)| c * 0.05 + f).collect();
        let offsets = [at - centre, at + 172e3 - centre, at - 180e3 - centre, -500e3, -320e3];
        let widths = [180e3, 60e3, 60e3, 180e3, 60e3];
        let keys = || (0..5).map(|i| i.to_string()).collect::<Vec<_>>();
        let out = Identifier::new().identified(&to_cs8(&x), fs, centre, &offsets, &widths, keys());
        let is = |o: &Identified| (o.classification.class, o.channel_hz, o.cdr.is_some());
        assert_eq!(is(&out[0]), ("fm_broadcast", Some(at), true));
        assert!(out[0].rds.is_some());
        for o in &out[1..3] {
            assert_eq!(is(o), ("cdr", Some(at), true), "{:?}", o.classification);
            assert_eq!(o.classification.family, "broadcast");
            assert!((o.freq_hz.unwrap() - at - 600.0).abs() < 20.0 && o.constellation().is_some());
        }
        assert_eq!(is(&out[3]), ("fm_broadcast", Some(centre - 500e3), false));
        assert!(out[4].cdr.is_none() && out[4].classification.class != "cdr", "{:?}", out[4].classification);
        // alone, in two bands of 100 kHz side by side
        let alone = received(&Station { spectrum: 2, mode: 2, ..Default::default() }, Path { snr_db: 12.0, ..path });
        let x: Vec<Complex32> = alone.iter().map(|v| v * 0.1).collect();
        let out = Identifier::new().identified(&to_cs8(&x), fs, centre, &[at + 40e3 - centre], &[210e3], vec!["a".into()]);
        assert_eq!(is(&out[0]), ("cdr", Some(at), true), "{:?}", out[0].classification);
    }

    /// HD Radio in the sidebands of an FM station: the station keeps its name, a sideband that the sweep found on its own
    /// is HD Radio, and the station next to it has none.
    #[test]
    fn hd_radio_is_read_beside_its_fm_station() {
        let (fs, centre, at) = (2.28e6, 98.4e6, 98.7e6);
        let mut cs8 = synth_fm(fs, 1.2, &[at - centre, -500e3], &[1, 2], 3);
        add_hd_radio(&mut cs8, fs, at - centre);
        let offsets = [at - centre, at + 164e3 - centre, at - 170e3 - centre, -500e3, -320e3];
        let widths = [180e3, 70e3, 60e3, 180e3, 60e3];
        let out = Identifier::new().identified(&cs8, fs, centre, &offsets, &widths, (0..5).map(|i| i.to_string()).collect());
        let is = |o: &Identified| (o.classification.class, o.channel_hz, o.hd.as_ref().and_then(|h| h.name.clone()));
        let name = Some("POP-FM".to_string());
        assert_eq!(is(&out[0]), ("fm_broadcast", Some(at), name.clone()));
        assert!(out[0].rds.is_some());
        for o in &out[1..3] {
            assert_eq!(is(o), ("hd_radio", Some(at), name.clone()), "{:?}", o.classification);
        }
        assert_eq!(is(&out[3]), ("fm_broadcast", Some(centre - 500e3), None));
        assert_ne!(out[4].classification.class, "hd_radio");
    }

    /// A drone's link is what a channel of its own is, and what covers several of them, but not a narrow signal it passes.
    #[test]
    fn an_expresslrs_link_is_read_in_a_capture() {
        let (fs, centre) = (8e6, 866.6e6);
        let mut x = cs8_to_complex(&synth_ism(fs, 1e9, 0.0, 1.0, 4));
        let tx = crate::elrs::Tx { version: 4, rate: 0, number: 0x0B5D, region: 0, telemetry: 3, wide: false, ppm: 3.0, amp: 0.1, answer_ppm: -3.0, answer_amp: 0.05 };
        tx.add_to(&mut x, fs, centre, 41.0);
        let at = [866.42e6 - centre, 866.5e6 - centre, 866.42e6 - centre];
        let out = Identifier::new().identified(&to_cs8(&x), fs, centre, &at, &[480e3, 5.5e6, 30e3], vec!["a".into(), "b".into(), "c".into()]);
        for o in &out[..2] {
            assert_eq!((o.classification.class, o.classification.family), ("elrs", "data"), "{:?}", o.classification);
            assert_eq!(o.elrs.as_ref().unwrap().links[0].packets_per_s, 200.0);
            assert!(o.lora.is_none());
        }
        assert_eq!((out[0].freq_hz, out[1].freq_hz), (Some(866.425e6), None));
        assert!(out[2].elrs.is_none());
    }

    /// A Sigfox frame at 600 Bd in a short capture goes to the narrow signal it is, and not to its neighbour.
    #[test]
    fn sigfox_is_read_in_a_capture() {
        let (fs, centre) = (4e6, 902.7e6);
        let mut x = cs8_to_complex(&synth_ism(fs, 1e9, 0.0, 0.6, 4));
        let p = crate::sigfox::made_up(0x0012_ABCD, 300, &[0x10, 0x20], false);
        let tx = crate::sigfox::Tx { bits: crate::sigfox::bits_of(&p, 0), baud: 600.0, offset_hz: -531e3, drift: 0.0, amp: 0.1 };
        tx.add_to(&mut x, fs, -0.2);
        let out = Identifier::new().identified(&to_cs8(&x), fs, centre, &[-530e3, -600e3], &[8e3, 8e3], vec!["a".into(), "b".into()]);
        assert_eq!((out[0].classification.class, out[0].classification.family), ("sigfox", "data"), "{:?}", out[0].classification);
        let m = &out[0].sigfox.as_ref().unwrap().messages[0];
        assert_eq!((m.id, m.seq, m.payload.as_slice()), (0x0012_ABCD, 300, &[0x10, 0x20][..]));
        assert!((out[0].freq_hz.unwrap() - (centre - 531e3)).abs() < 10.0);
        assert!(out[1].sigfox.is_none());
    }

    /// Analogue TV in a UHF channel's capture names every piece of the channel; an FPV camera on 5.8 GHz in a wide
    /// capture is video in FM, and the same at 100 MHz, where no such video exists, is suspected of being an image.
    #[test]
    fn analogue_video_is_told_by_its_lines() {
        let (fs, centre) = (64e6 / 7.0, 618e6);
        let x = crate::video::synth::am(fs, -2.75e6, 0.12, 625, true, 5.5, 0.0, 0.02, 1);
        let out = Identifier::new().identified(&to_cs8(&x), fs, centre, &[-2.75e6, 0.4e6, 2.75e6], &[1.2e6, 1.2e6, 0.3e6], vec!["a".into(), "b".into(), "c".into()]);
        for o in &out {
            assert_eq!((o.classification.class, o.classification.family), ("analog_tv", "tv"), "{:?}", o.classification);
            assert_eq!(o.channel_hz, Some(centre));
            assert!((o.freq_hz.unwrap() - 615.25e6).abs() < 2e3, "{:?}", o.freq_hz);
            assert_eq!(o.video.as_ref().map(|v| (v.colour, v.system)), Some((Some("PAL"), Some("B/G"))));
        }
        let fs = 20e6;
        let cs8 = synth_fm_video(fs, 0.5e6, 0.08, 2);
        for (centre, family) in [(5740e6, "data"), (100e6, "unknown")] {
            let out = Identifier::new().identified(&cs8, fs, centre, &[0.5e6], &[14e6], vec!["fpv".into()]);
            let c = &out[0].classification;
            assert_eq!((c.class, c.family), ("fm_video", family), "{centre}: {c:?}");
        }
    }

    /// What a sweep finds of a wireless camera are narrow pieces, in a wide capture or in one that holds only a part of its
    /// FM. All are that camera, with its middle for their frequency; where nothing else is, nothing is found.
    #[test]
    fn a_camera_is_told_from_the_pieces_a_sweep_finds() {
        let keys = || ["a", "b", "c"].map(String::from).to_vec();
        for (fs, seconds) in [(20e6, 0.25), (4.56e6, 0.4)] {
            // the narrow capture's filter leaves a part of it
            let up = if fs < 10e6 { 4 } else { 1 };
            let x = crate::video::synth::fm(fs * up as f64, 0.4e6, seconds, 625, true, 6.0, 3e6, 20e-6, 0.02, 6);
            let x: Vec<Complex32> = if up > 1 { crate::filter::convolve_same(&x, &crate::filter::lowpass(97, 2e6, fs * up as f64)).into_iter().step_by(up).collect() } else { x };
            let out = Identifier::new().identified(&to_cs8(&x), fs, 2414e6, &[-0.8e6, 0.3e6, 1.2e6], &[400e3, 250e3, 1.2e6], keys());
            for o in &out {
                assert_eq!(o.classification.class, "fm_video", "{fs} {}: {:?}", o.key, o.classification);
                assert!((o.freq_hz.unwrap() - 2414.4e6).abs() < 1.5e6, "{fs}: {:?}", o.freq_hz);
            }
        }
        // noise as uneven as a sum of a few uniform ones
        let mut seed = 3u32;
        let mut noise = || (0..4).map(|_| { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (seed >> 8) as f32 / (1 << 24) as f32 - 0.5 }).sum::<f32>();
        let x: Vec<Complex32> = (0..4_000_000).map(|_| Complex32::new(noise(), noise()) * 0.2).collect();
        let out = Identifier::new().identified(&to_cs8(&x), 20e6, 2414e6, &[-0.8e6, 0.3e6, 1.2e6], &[400e3, 250e3, 1.2e6], keys());
        assert!(out.iter().all(|o| o.video.is_none()));
    }

    /// A game console's modulator outside the TV channels, where the app has only narrow targets: its vision carrier in a
    /// narrow capture, and in a wide one the pieces of the picture beside it, are analogue TV and no voices.
    #[test]
    fn a_console_is_analogue_tv_piece_by_piece() {
        let line = 15_602.2 * (1.0 + 20e-6);
        let fs = 2.28e6;
        let x = crate::video::synth::console(fs, 0.3e6, 1.0, line, 312, 0.01, 4);
        let out = Identifier::new().identified(&to_cs8(&x), fs, 401.3e6, &[0.3e6], &[250e3], vec!["carrier".into()]);
        assert_eq!(out[0].classification.class, "analog_tv", "{:?}", out[0].classification);
        assert!((out[0].freq_hz.unwrap() - 401.6e6).abs() < 2e3 && out[0].nfm.is_none() && out[0].am.is_none());
        let fs = 10e6;
        let x = crate::video::synth::console(fs, 1.5e6, 0.4, line, 312, 0.01, 5);
        let keys = ["whole", "beside", "sideband"].map(String::from).to_vec();
        let out = Identifier::new().identified(&to_cs8(&x), fs, 400e6, &[0.0, 1.5e6 - 280e3, 1.5e6 + 2.2e6], &[7.5e6, 250e3, 250e3], keys);
        for o in &out {
            assert_eq!(o.classification.class, "analog_tv", "{}: {:?}", o.key, o.classification);
            assert!(o.video.as_ref().is_some_and(|v| v.console && v.lines == 312), "{}", o.key);
        }
    }

    /// AM broadcasters on the short waves, music or speech, are named so from a capture beside the sweep's target; the
    /// same station above 26.1 MHz, where no broadcaster is, and a keyed transmission on the short waves stay voice.
    #[test]
    fn a_voice_in_single_sideband_says_where_to_tune() {
        let (fs, centre, dial) = (2.28e6, 7.4e6, 7.153_2e6);
        for lower in [true, false] {
            // a sweep in steps of 78 kHz puts it up to half a step off, and another target lies nearby
            let cs8 = synth_ssb(fs, dial - centre, lower, 1.5, 3);
            let at = [dial - 36e3 - centre, 7.26e6 - centre];
            let out = Identifier::new().identified(&cs8, fs, centre, &at, &[78e3; 2], vec!["voice".into(), "nothing".into()]);
            let c = &out[0].classification;
            assert!(c.class == "ssb_voice" && c.family == "voice", "{c:?}");
            assert_eq!(c.evidence.iter().find(|e| e.key == "ssb_pitch").and_then(|e| e.detail.as_deref()), Some(if lower { "lsb" } else { "usb" }));
            assert!((out[0].freq_hz.unwrap() - dial).abs() < 20.0, "{:?}", out[0].freq_hz);
            assert_ne!(out[1].classification.class, "ssb_voice");
        }
        // where nobody talks that way it is not looked for
        let cs8 = synth_ssb(fs, 100e3, false, 1.5, 3);
        let out = Identifier::new().identified(&cs8, fs, 460e6, &[100e3], &[20e3], vec!["voice".into()]);
        assert_ne!(out[0].classification.class, "ssb_voice");
    }

    #[test]
    fn an_am_broadcaster_is_told_from_am_voice() {
        let (fs, centre) = (2.28e6, 9.5e6);
        for (music, at) in [(true, 9.42e6), (false, 9.635e6)] {
            let cs8 = synth_am_station(fs, at - centre, 1.5, music, 4);
            let out = Identifier::new().identified(&cs8, fs, centre, &[at + 20e3 - centre], &[20e3], vec!["am".into()]);
            let c = &out[0].classification;
            assert!(c.class == "am_broadcast" && c.family == "broadcast", "music {music}: {c:?} {:?}", out[0].am);
            assert_eq!(out[0].channel_hz, Some(at), "music {music}");
        }
        let centre = 27.1e6;
        let cs8 = synth_am_station(fs, 27.185e6 - centre, 1.5, false, 4);
        let out = Identifier::new().identified(&cs8, fs, centre, &[27.185e6 - centre], &[20e3], vec!["am".into()]);
        assert_eq!(out[0].classification.class, "am_voice", "{:?}", out[0].am);
        // two-way radio keys off between the overs: that has to happen within the capture
        let centre = 11.9e6;
        let keyed = crate::am::synth_capture(fs, 0.1e6, 1.5, 0.8, 0.4, 3.0, 3);
        let out = Identifier::new().identified(&keyed, fs, centre, &[0.1e6], &[20e3], vec!["am".into()]);
        assert_eq!(out[0].classification.class, "am_voice", "{:?}", out[0].am);
    }

    #[test]
    fn what_rescuers_home_in_on() {
        let (fs, centre) = (2.28e6, 121.2e6);
        let cs8 = to_cs8(&crate::homing::synth(fs, 303e3, 1.5, 3.0, 1_500.0, 420.0));
        let out = Identifier::new().identified(&cs8, fs, centre, &[310e3], &[20e3], vec!["a".into()]);
        let c = &out[0].classification;
        assert_eq!((c.class, c.family, out[0].channel_hz), ("homing", "voice", Some(121.5e6)), "{c:?}");
        assert!(out[0].homing.is_some_and(|b| b.distress));
    }

    /// A gas meter in mode N and a POCSAG pager 180 kHz from it, in one capture: each target keeps its own name. The
    /// sweep may join the two into one wide detection, with its peak at 169.578 MHz.
    #[test]
    fn a_meter_does_not_take_the_pager_beside_it() {
        let (fs, centre) = (4.56e6, 169.5e6);
        let mut cs8 = synth_pager("POCSAG", fs, 169.6125e6 - centre, 1.5, 11);
        add_meter_n(&mut cs8, fs, centre, 5.8);
        let mut id = Identifier::new();
        let out = id.identified(&cs8, fs, centre, &[169.43125e6 - centre, 169.578e6 - centre], &[250e3, 250e3], vec!["meter".into(), "pager".into()]);
        let classes: Vec<&str> = out.iter().map(|i| i.classification.class).collect();
        assert_eq!(classes, ["wmbus", "pocsag"], "{:?}", out.iter().map(|i| (i.meters.is_some(), i.pager.is_some())).collect::<Vec<_>>());
        // one detection over both, its peak on the pager: the pager
        let out = id.identified(&cs8, fs, centre, &[169.578e6 - centre], &[400e3], vec!["both".into()]);
        assert_eq!(out[0].classification.class, "pocsag");
        // the meter alone, its peak a few bins off its channel
        let mut alone = to_cs8(&noise(cs8.len() / 2, 0.03, 13));
        add_meter_n(&mut alone, fs, centre, 5.8);
        let out = id.identified(&alone, fs, centre, &[169.3824e6 - centre], &[294e3], vec!["meter".into()]);
        assert_eq!(out[0].classification.class, "wmbus");
    }

    /// C-V2X's channel, which the sweep breaks into the places its bursts fell on: each piece is the whole of it. What
    /// is on 802.11p in a capture as wide stays that.
    #[test]
    fn vehicles_by_c_v2x_and_by_802_11p() {
        let keys = || vec!["a".into(), "b".into(), "c".into()];
        let out = Identifier::new().identified(&synth_cv2x(-31e3, 0.3, 1), 20e6, 5915e6, &[-7.2e6, 0.4e6, 6.5e6], &[3.4e6, 7e6, 3.6e6], keys());
        for o in &out {
            assert_eq!((o.classification.class, o.channel_hz), ("v2x", Some(5915e6)), "{:?}", o.classification);
            assert!(o.classification.evidence.iter().any(|e| e.key == "v2x_packets" && e.detail.as_deref() == Some("C-V2X 4")), "{:?}", o.classification);
            let r = o.v2x.as_ref().expect("stations");
            assert_eq!(r.stations.iter().map(|s| s.kind).collect::<Vec<_>>(), [5, 5, 8, 15]);
            assert_eq!(r.warnings, [crate::v2x::Warning { cause: 91, sub: 0 }]);
            assert!(o.lte.iter().all(|c| c.cells.is_empty()) && o.nr.is_empty() && o.wifi.is_none());
        }
        // at a rate it is not read at, it has LTE's symbol and still is no base station
        let x = crate::filter::resample_poly(&cs8_to_complex(&synth_cv2x(0.0, 0.3, 1)), 4, 5);
        let out = Identifier::new().identified(&to_cs8(&x), 16e6, 5915e6, &[0.0], &[14e6], vec!["a".into()]);
        assert!(!["lte", "ofdm_lte_nr", "nr", "umts", "v2x"].contains(&out[0].classification.class), "{:?}", out[0].classification);
        // ITS-G5 5 MHz below the middle
        let mut x = crate::filter::resample_poly(&cs8_to_complex(&synth_v2x(0.0, 0.3, 1)), 2, 1);
        crate::fm::Mixer::new(5e6, 20e6).process(&mut x);
        let out = Identifier::new().identified(&to_cs8(&x), 20e6, 5915e6, &[-5e6], &[8e6], vec!["a".into()]);
        assert_eq!((out[0].v2x.as_ref().map(|r| (r.standard, r.channel)), out[0].channel_hz), (Some(("ITS-G5", 182)), Some(5910e6)));
    }

    /// The sweep's bins are tens of kHz wide: a narrow signal's target can lie 40 kHz beside it and be 400 kHz wide.
    /// A signal no decoder names is shown where it is and as wide as it is, as one a decoder names is.
    #[test]
    fn a_narrow_signal_is_shown_where_it_is_not_where_the_sweep_put_it() {
        let (fs, centre, at) = (4.56e6, 424.8e6, 425.0125e6);
        let cell = synth_tetra(fs, at - centre, 0.5, 1);
        // π/4-DQPSK at 18 kBd as TETRA sends it, but with no synchronisation bursts: nothing reads it
        let mut g = crate::voice::Lcg(3);
        let mut phase = 0f32;
        let symbols: Vec<Complex32> = (0..9000)
            .map(|_| {
                phase += (2 * ((g.next() + 0.5) * 4.0) as usize % 8 + 1) as f32 * std::f32::consts::FRAC_PI_4;
                Complex32::from_polar(1.0, phase)
            })
            .collect();
        let pass = crate::psk::Pass { seconds: 0.5, fs, offset_hz: at - centre + 300.0, doppler_hz_s: 0.0, drift_ppm: 20.0, noise: 0.0, start_s: 0.0 };
        let x = crate::psk::place(&symbols, 18_000.0, 0.35, false, &pass, 3);
        let p = x.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / x.len() as f64;
        let k = 0.25 / p.sqrt() as f32;
        let n = noise(x.len(), 0.25 * 10f32.powf(-25.0 / 20.0) * (fs as f32 / 24.3e3).sqrt() / 2f32.sqrt(), 4);
        let plain = to_cs8(&x.iter().zip(&n).map(|(v, e)| v * k + e).collect::<Vec<_>>());
        let mut id = Identifier::new();
        for (what, cs8, class, f0) in [("TETRA", cell, "tetra", at), ("π/4-DQPSK", plain, "psk_continuous", at + 300.0)] {
            for (err, width) in [(-42e3, 392e3), (20e3, 250e3)] {
                let r = &id.identified(&cs8, fs, centre, &[at - centre + err], &[width], vec!["t".into()])[0];
                assert_eq!(r.classification.class, class, "{what} {err}");
                let (f, w) = (r.freq_hz.expect("frequency"), r.width_hz.expect("width"));
                assert!((f - f0).abs() < 500.0, "{what} {err}: {f}");
                assert!((20e3..27e3).contains(&w), "{what} {err}: {w}");
            }
        }
    }

    /// The looks at the satellites' bands the app takes now and then: the demo's satellites, on their frequency exactly.
    #[test]
    fn a_look_at_each_band_finds_the_satellites() {
        use crate::gnss::Band;
        // GLONASS's channels need a wide one, centred on the middle of them
        for (band, fs, aside, w, least) in [(Band::L1, 4.56e6, 1e6, 2.046e6, 7), (Band::B1I, 4.56e6, 0.5e6, 2.046e6, 5), (Band::G1, 12e6, -281_250.0, 8.4e6, 5)] {
            let cs8 = synth_gnss(band.class(), fs, -aside, 0.06, 0.0, 3);
            let at = if band == Band::G1 { 0.0 } else { -aside };
            let out = Identifier::new().identified(&cs8, fs, band.hz() + aside, &[at], &[w], vec!["gnss".into()]);
            let sky = out[0].gnss.as_ref().unwrap_or_else(|| panic!("satellites on {band:?}"));
            assert_eq!(out[0].classification.class, band.class());
            assert!(sky.satellites.len() >= least, "{band:?}: {sky:?}");
            assert_eq!(out[0].freq_hz, Some(band.hz()));
        }
    }

    /// A sweep across L1 is a jammer; the same sweep where no satellite transmits is only a sweep.
    #[test]
    fn a_sweep_across_l1_is_a_jammer() {
        let fs = 20e6;
        let mut x = crate::chirp::synth(fs, 0.02, 0.0, 12e6, 9e-6, 0.4);
        for (v, n) in x.iter_mut().zip(noise(400_000, 0.05, 7)) {
            *v += n;
        }
        let cs8 = to_cs8(&x);
        for (centre, class) in [(crate::gnss::L1_HZ, "gnss_jammer"), (2_450e6, "chirp")] {
            let out = Identifier::new().identified(&cs8, fs, centre, &[0.0], &[12e6], vec!["sweep".into()]);
            assert_eq!(out[0].classification.class, class, "{:?}", out[0].classification);
        }
    }

    /// Radars that see beyond the horizon as they arrive: by two ways through the ionosphere, one a millisecond later.
    #[test]
    fn a_radar_over_the_horizon() {
        let fs = 2.28e6;
        for (span, sps, noise_level) in [(14e3, 50.0, 0.05), (10e3, 7.0, 0.05), (20e3, 66.66, 0.2), (60e3, 92.0, 0.2), (10e3, 100.0, 0.2)] {
            let x = crate::chirp::synth(fs, 1.5, 300e3, span, 1.0 / sps, 0.2);
            let late = (fs * 1.1e-3) as usize;
            let x: Vec<Complex32> = x.iter().enumerate().map(|(i, v)| v + if i < late { Complex32::default() } else { x[i - late] * 0.4 }).collect();
            let x: Vec<Complex32> = x.iter().zip(noise(x.len(), noise_level, 5)).map(|(v, n)| v + n).collect();
            for width in [span * 1.1, span + 50e3] {
                let out = Identifier::new().identified(&to_cs8(&x), fs, 14.2e6, &[300e3], &[width], vec!["radar".into()]);
                let c = &out[0].classification;
                let s = out[0].features.sweep.as_ref();
                assert_eq!(c.class, "radar_oth", "{span} {sps} {width}: {c:?} {s:?}");
                let s = s.unwrap();
                assert!((s.period_s * sps as f32 - 1.0).abs() < 0.02 && (s.span_hz / span as f32 - 1.0).abs() < 0.1, "{s:?}");
            }
        }
    }
}

#[cfg(test)]
mod eye_tests {
    use super::*;

    /// The demo's GSM cell, DECT base and radiosonde: each decoder hands over the eye of what it read.
    #[test]
    fn the_demo_gmsk_and_gfsk_show_their_eye() {
        let cases: [(&str, f64, Vec<u8>, f64, f64, f64, f64); 4] = [
            // GSM channels lie on a 200 kHz grid; DECT needs a capture of 3 MS/s or more
            ("gsm", 2.28e6, synth_gsm(2.28e6, 400e3, 1.2, false, 5), 935.0e6, 400e3, 200e3, 67_708.0),
            ("dect", 4.56e6, synth_dect(4.56e6, -400e3, 0.2, 6), 1_899.8e6, -400e3, 1.2e6, 288e3),
            ("sonde", 2.28e6, synth_rs41(2.28e6, 250e3, 600.0, 1.5, 50.1, 18.5, 7), 403.0e6, 250e3, 10e3, 2400.0),
            ("tetrapol", 2.28e6, synth_tetrapol(2.28e6, -300e3, 1.7, 1.5, 8), 442.9e6, -300e3, 10e3, 2000.0),
        ];
        for (name, fs, cs8, centre, off, width, deviation) in cases {
            let out = Identifier::new().identified(&cs8, fs, centre, &[off], &[width], vec![name.into()]);
            let e = out[0].eye().unwrap_or_else(|| panic!("{name}: {:?}", out[0].classification));
            assert!((e.deviation_hz.unwrap() as f64 / deviation - 1.0).abs() < 0.05, "{name}: {:?}", e.deviation_hz);
            assert!(e.error < 0.15, "{name}: {}", e.error);
            assert!(out[0].constellation().is_none(), "{name}: the eye, not points");
        }
    }
}
