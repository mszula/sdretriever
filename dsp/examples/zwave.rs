//! Z-Wave networks in a cs8 recording, on every channel it covers:
//!   cargo run --release --example zwave -- capture.cs8 FC_MHz FS
//! or the demo network, to try the chain end to end (the recording is centred on 869.3 MHz, FS from 2 MS/s):
//!   cargo run --release --example zwave -- --synth out.cs8 FS
use rustfft::num_complex::Complex32;
use sdretriever_dsp::zwave::{add_demo, scan_cs8};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let fs: f64 = a[2].parse().unwrap();
        let mut x = vec![Complex32::default(); (fs * 10.0) as usize];
        add_demo(&mut x, fs, 869.3e6, 0.0);
        let cs8: Vec<u8> = x.iter().flat_map(|v| [(v.re * 128.0).round() as i8 as u8, (v.im * 128.0).round() as i8 as u8]).collect();
        std::fs::write(&a[1], cs8).unwrap();
        return;
    }
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let cs8 = std::fs::read(&a[0]).unwrap();
    let t = std::time::Instant::now();
    let report = scan_cs8(&cs8, fs, fc * 1e6);
    let took = t.elapsed();
    for n in report.iter().flat_map(|r| &r.networks) {
        println!("{:08X} {n:?}", n.home);
    }
    println!("{} ms", took.as_millis());
}
