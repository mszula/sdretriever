//! Browser layer. wasm-bindgen turns Vec<f32> and &[u8] into Float32Array and Uint8Array (copies).

use std::collections::HashMap;

use rustfft::num_complex::Complex32;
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
}

/// Recognises signals in IQ captures. Keeps RDS per target key, so a station's name and RadioText fill in
/// over several captures.
#[wasm_bindgen]
pub struct Identifier {
    rds: HashMap<String, rds::Accumulator>,
}

#[wasm_bindgen]
impl Identifier {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self { rds: HashMap::new() }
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
        let mut iq = cs8_to_complex(cs8);
        // HackRF's DC spike
        let mean = iq.iter().sum::<Complex32>() / iq.len().max(1) as f32;
        for v in &mut iq {
            *v -= mean;
        }
        let mut out = Vec::new();
        for ((off, w), key) in offsets.iter().zip(widths).zip(keys) {
            let f = features::analyze(&iq, fs, *off, *w);
            let mut classification = classify::classify(&f);
            let rds = f.fm.as_ref().filter(|fm| !fm.groups.is_empty()).and_then(|fm| {
                let acc = self.rds.entry(key.clone()).or_insert_with(rds::Accumulator::new);
                acc.add(&fm.groups);
                acc.station()
            });
            // OFDM with LTE's symbol: confirm with the PSS/SSS and read the cell IDs
            let lte = if classification.class == "ofdm_lte_nr" {
                crate::lte::carriers_in(&iq, fs, center_hz, *off - *w / 2.0, *off + *w / 2.0)
            } else {
                Vec::new()
            };
            if lte.iter().any(|c| !c.cells.is_empty()) {
                classify::confirm_lte(&mut classification, &lte);
            }
            // short bursts about 1 MHz wide: try Bluetooth LE advertising, the CRC decides
            let ble = if ble_candidate(&f, fs) { crate::ble::report(&iq, fs, *off) } else { None };
            if let Some(r) = &ble {
                classify::confirm_ble(&mut classification, r);
            }
            out.push(Identified { key, features: f, classification, rds, lte, ble });
        }
        // plain objects and null for None, as the app's types expect (and as JSON export keeps them)
        out.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn forget(&mut self, key: &str) {
        self.rds.remove(key);
    }
}

impl Default for Identifier {
    fn default() -> Self {
        Self::new()
    }
}

/// Listening to a broadcast FM station: cs8 in, mono audio out, RDS from the last few seconds on request.
#[wasm_bindgen]
pub struct FmListener {
    demod: fm::FmDemod,
    audio: fm::MonoAudio,
    mpx: Vec<f32>,
    keep: usize,
    rds: rds::Accumulator,
    disc: Vec<f32>,
}

#[wasm_bindgen]
impl FmListener {
    /// `offset_hz`: station minus the tuned frequency; `deemphasis_us`: 50 (most of the world) or 75 (Americas).
    #[wasm_bindgen(constructor)]
    pub fn new(fs: f64, offset_hz: f64, deemphasis_us: f64) -> Self {
        let demod = fm::FmDemod::new(fs, offset_hz);
        let audio = fm::MonoAudio::new(demod.fs1, deemphasis_us);
        let keep = (demod.fs_mpx * 4.0) as usize;
        Self { demod, audio, mpx: Vec::new(), keep, rds: rds::Accumulator::new(), disc: Vec::new() }
    }

    pub fn audio_rate(&self) -> f64 {
        self.audio.fs
    }

    /// Raw HackRF bytes in, audio samples out.
    pub fn push(&mut self, cs8: &[u8]) -> Vec<f32> {
        let iq = cs8_to_complex(cs8);
        self.disc.clear();
        self.demod.process(&iq, &mut self.disc, &mut self.mpx);
        if self.mpx.len() > self.keep * 2 {
            self.mpx.drain(..self.mpx.len() - self.keep);
        }
        let mut out = Vec::with_capacity(self.disc.len() / 8);
        self.audio.process(&self.disc, &mut out);
        out
    }

    /// Decodes RDS from the last ~4 s and merges it into the station; call every couple of seconds.
    pub fn rds(&mut self) -> Result<JsValue, JsValue> {
        let start = self.mpx.len().saturating_sub(self.keep);
        let d = rds::decode_mpx(&self.mpx[start..], self.demod.fs_mpx);
        self.rds.add(&d.groups);
        serde_wasm_bindgen::to_value(&self.rds.station()).map_err(|e| JsValue::from_str(&e.to_string()))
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
        ("RADIO 1 ", "Wiadomosci o pelnej godzinie", 0x3201, 1),
        ("POP FM  ", "Teraz gra: Zespol Testowy - Eter", 0x3202, 10),
        ("ROCK 99 ", "Rockowy wieczor do polnocy", 0x3203, 11),
        ("KLASYKA ", "Chopin - Nokturn Es-dur op. 9", 0x3204, 14),
        ("MIASTO  ", "Korki na obwodnicy, objazd przez centrum", 0x3205, 3),
        ("JAZZ FM ", "Jazz na dobranoc", 0x3206, 24),
    ];
    let stations: Vec<crate::rds_synth::SynthStation> = offsets
        .iter()
        .zip(ids)
        .map(|(&o, &id)| {
            let (ps, rt, pi, pty) = NAMES[id as usize % NAMES.len()];
            crate::rds_synth::SynthStation { offset_hz: o, pi, ps: ps.into(), rt: rt.into(), pty, level: 0.25 }
        })
        .collect();
    crate::rds_synth::synth_cs8(fs, seconds, &stations, 0.03, seed as u64)
}
