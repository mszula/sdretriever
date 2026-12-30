//! The calls of ships (DSC) in a cs8 recording, on every channel for them in it at once: VHF channel 70 (156.525 MHz),
//! medium and short waves:
//!   cargo run --release --example dsc -- capture.cs8 FC_MHz FS
use rustfft::num_complex::Complex32;
use sdretriever_dsp::dsc_live::Listener;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let seconds = iq.len() as f64 / fs;
    // a call that ends with the recording is read a moment later
    iq.resize(iq.len() + fs as usize, Complex32::default());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, fc);
    println!("listening on {} kHz", l.summary.channels.iter().map(|hz| format!("{}", hz / 1e3)).collect::<Vec<_>>().join(", "));
    // a quarter of a second at a time, as the radio worker gets it
    let mut read = 0;
    for c in iq.chunks((fs / 4.0) as usize) {
        let n = l.push(c);
        for call in &l.summary.calls[read.min(n)..] {
            println!("{call:?}");
        }
        read = n;
    }
    println!("{read} calls in {seconds:.1} s, read in {} ms", t.elapsed().as_millis());
}
