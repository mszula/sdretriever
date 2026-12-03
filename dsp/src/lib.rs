//! eter DSP. The core is plain Rust with no JS types, so `cargo test` and the examples run natively;
//! the thin `wasm` layer exposes it to the browser through wasm-bindgen.

pub mod adsb;
pub mod am;
pub mod aprs;
pub mod ble;
pub mod classify;
pub mod dab;
pub mod dect;
pub mod dmr;
pub mod dvbt2;
pub mod detector;
pub mod features;
pub mod filter;
pub mod fm;
pub mod gsm;
pub mod ism;
pub mod lte;
pub mod rds;
pub mod rds_synth;
pub mod receiver;
pub mod wifi;
pub mod wifi_ofdm;
pub mod rtl_sweep;
pub mod sweep;
pub mod tetra;
pub mod vor;
pub mod wasm;
