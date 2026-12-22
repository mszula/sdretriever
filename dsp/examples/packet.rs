//! Packet radio at 9600 bit/s (G3RUH) on one channel of a cs8 recording:
//!   cargo run --release --example packet -- capture.cs8 FC_MHz FS CHANNEL_MHz
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::g3ruh::report;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs, channel): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match report(&iq, fs, (channel - fc) * 1e6) {
        Some(r) => {
            for p in &r.packets {
                println!("{p:?}");
            }
            println!("{} frames in {:.1} s", r.packets.len(), r.seconds);
        }
        None => println!("no packet"),
    }
}
