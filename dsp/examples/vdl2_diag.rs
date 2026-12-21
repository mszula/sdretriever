//! Development: preamble candidates on one VDL2 channel of a recording.
//!   cargo run --release --example vdl2_diag -- capture.cs8 FC_MHz FS CHANNEL_MHz [MIN_SCORE]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::vdl2::diagnose;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs, ch): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let min: f32 = a.get(4).map_or(0.7, |s| s.parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    for (t, sc, db, len, frames) in diagnose(&iq, fs, (ch - fc) * 1e6, min) {
        println!("{t:7.4} s score {sc:.3} power +{db:.1} dB header len {len:?} frames {frames}");
    }
}
