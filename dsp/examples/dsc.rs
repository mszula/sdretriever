//! Digital selective calls on VHF channel 70 (156.525 MHz) in a cs8 recording:
//!   cargo run --release --example dsc -- capture.cs8 FC_MHz FS
use sdretriever_dsp::dsc::report;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match report(&iq, fs, fc * 1e6) {
        Some(r) => {
            for c in &r.calls {
                println!("{c:?}");
            }
            println!("{} calls in {:.1} s", r.calls.len(), r.seconds);
        }
        None => println!("no call"),
    }
}
