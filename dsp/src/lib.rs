//! eter DSP. The core is plain Rust with no JS types, so `cargo test` and the examples run natively;
//! the thin `wasm` layer exposes it to the browser through wasm-bindgen.

pub mod detector;
pub mod rtl_sweep;
pub mod sweep;
pub mod wasm;
