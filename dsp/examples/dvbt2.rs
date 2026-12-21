//! DVB-T2 P1 symbols in a cs8 capture at a channel's elementary rate (64/7 MS/s for 8 MHz, 8 MS/s for 7 MHz),
//! centred on the channel:
//!   cargo run --release --example dvbt2 -- capture.cs8 [7]
use sdretriever_dsp::dvbt2::{FS_7MHZ, FS_8MHZ, report};
use sdretriever_dsp::filter::cs8_to_complex;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs = if a.get(1).map(String::as_str) == Some("7") { FS_7MHZ } else { FS_8MHZ };
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let t = std::time::Instant::now();
    let Some(r) = report(&iq, fs, 0.0) else {
        println!("no P1 ({} ms)", t.elapsed().as_millis());
        return;
    };
    println!("{:?} FFT {:?} guards {:?} mixed {} frame {:?} ms, {} ms", r.preamble, r.fft, r.guards, r.mixed, r.frame_ms, t.elapsed().as_millis());
    for p in &r.p1 {
        println!("  P1 at {:9.1} µs  S1 {:03b} S2 {:04b}  quality {:.2}  offset {:+.0} Hz", p.at_us, p.s1, p.s2, p.quality, p.freq_offset_hz);
    }
}
