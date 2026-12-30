//! Platforms of Argos on 401.65 MHz in a cs8 recording:
//!   cargo run --release --example argos -- capture.cs8 FC_MHz FS
use sdretriever_dsp::argos::report;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    match report(&cs8_to_complex(&std::fs::read(&a[0]).unwrap()), fs, fc * 1e6) {
        Some(r) => r.platforms.iter().for_each(|p| println!("{:7.1} s {:.4} MHz {:.0} dB, {} times: {}, {} bytes", p.last_s, p.hz / 1e6, p.db, p.bursts, p.id, p.bytes)),
        None => println!("none"),
    }
}
