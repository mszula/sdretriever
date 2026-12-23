//! UAT on 978 MHz in a cs8 recording that covers it:
//!   cargo run --release --example uat -- capture.cs8 FC_MHz FS
//! Aircraft with what they say; of the ground stations' uplinks only how many there were.
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::uat::{CHANNEL_HZ, report};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    match report(&iq, fs, CHANNEL_HZ - fc * 1e6) {
        Some(r) => {
            for p in &r.aircraft {
                println!("{p:?}");
            }
            for w in &r.weather {
                println!("{} {} {}", w.kind, w.place, w.text);
            }
            println!("{} frames, {} uplinks from {} stations in {:.1} s, {} ms", r.frames, r.uplinks, r.stations, r.seconds, t.elapsed().as_millis());
        }
        None => println!("no UAT"),
    }
}
