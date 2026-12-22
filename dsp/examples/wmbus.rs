//! Wireless M-Bus meters (modes T and C on 868.95 MHz, mode N in the 169.4 MHz band) in a cs8 recording:
//!   cargo run --release --example wmbus -- capture.cs8 FC_MHz FS
//! or the demo meter, to try the chain end to end (the recording is centred on 868.7 MHz):
//!   cargo run --release --example wmbus -- --synth out.cs8 FS
use rustfft::num_complex::Complex32;
use sdretriever_dsp::wmbus::{CHANNEL_HZ, add_demo, scan_cs8, scan_n_cs8};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let fs: f64 = a[2].parse().unwrap();
        let mut x = vec![Complex32::default(); (fs * 10.0) as usize];
        add_demo(&mut x, fs, CHANNEL_HZ - 868.7e6, 0.0);
        let cs8: Vec<u8> = x.iter().flat_map(|v| [(v.re * 128.0).round() as i8 as u8, (v.im * 128.0).round() as i8 as u8]).collect();
        std::fs::write(&a[1], cs8).unwrap();
        return;
    }
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let t = std::time::Instant::now();
    let cs8 = std::fs::read(&a[0]).unwrap();
    for m in scan_cs8(&cs8, fs, CHANNEL_HZ - fc * 1e6).into_iter().chain(scan_n_cs8(&cs8, fs, fc * 1e6)) {
        println!("{m:?}");
    }
    println!("{} ms", t.elapsed().as_millis());
}
