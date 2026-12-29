//! Distress beacons on 406 MHz in a cs8 recording:
//!   cargo run --release --example sarsat -- capture.cs8 FC_MHz FS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::sarsat::scan;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let found = scan(&iq, fs, fc * 1e6);
    for b in &found {
        println!("{b:?}");
    }
    println!("{} bursts in {:.1} s", found.len(), iq.len() as f64 / fs);
}
