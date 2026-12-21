//! Ships from a cs8 recording around 162 MHz, both AIS channels at once:
//!   cargo run --release --example ais -- capture.cs8 FC_MHz FS
use rustfft::num_complex::Complex32;
use sdretriever_dsp::ais::Listener;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, fc);
    // USB-sized pieces, as the radio worker gets them
    for c in iq.chunks(1 << 18) {
        l.push(c);
    }
    l.push(&vec![Complex32::default(); (fs * 0.2) as usize]);
    println!("{:.1} s: {} messages, {} stations ({} ms)", iq.len() as f64 / fs, l.summary.messages, l.summary.ships.len(), t.elapsed().as_millis());
    for s in &l.summary.ships {
        println!("  {:09} {} messages, {:.1}-{:.1} s: {:?}", s.last.mmsi, s.messages, s.first_s, s.last_s, s.last);
    }
}
