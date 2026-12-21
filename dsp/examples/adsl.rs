//! ADS-L aircraft in a cs8 recording, on every channel it covers:
//!   cargo run --release --example adsl -- capture.cs8 FC_MHz FS
//! or the demo's aircraft, to try the chain end to end (the recording is centred on 868.9 MHz, FS from 2 MS/s):
//!   cargo run --release --example adsl -- --synth out.cs8 FS
use rustfft::num_complex::Complex32;
use sdretriever_dsp::adsl::{add_demo, packets_cs8, scan_cs8};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let fs: f64 = a[2].parse().unwrap();
        let mut x = vec![Complex32::default(); (fs * 6.0) as usize];
        add_demo(&mut x, fs, 868.9e6, 0.0, 0.0, 0.0);
        let cs8: Vec<u8> = x.iter().flat_map(|v| [v.re, v.im]).map(|v| (v * 128.0).round() as i8 as u8).collect();
        std::fs::write(&a[1], cs8).unwrap();
        return;
    }
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let cs8 = std::fs::read(&a[0]).unwrap();
    for p in packets_cs8(&cs8, fs, fc * 1e6) {
        println!("{:8.3} s  {:.4} MHz  {:6}  {:.1} dB  {}{}", p.at_s, p.freq_hz / 1e6, p.link, p.snr_db, p.kind, if p.relayed { ", relayed" } else { "" });
    }
    let t = std::time::Instant::now();
    let report = scan_cs8(&cs8, fs, fc * 1e6);
    let took = t.elapsed();
    for a in report.iter().flat_map(|r| &r.aircraft) {
        println!("{a:?}");
    }
    println!("{:?}, {} ms", report.map(|r| (r.packets, r.other)), took.as_millis());
}
