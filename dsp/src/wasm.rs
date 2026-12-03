//! Browser layer. wasm-bindgen turns Vec<f32> and &[u8] into Float32Array and Uint8Array (copies).

use wasm_bindgen::prelude::*;

use crate::{detector, rtl_sweep, sweep};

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
