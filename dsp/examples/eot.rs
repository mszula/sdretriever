//! End-of-train devices in a cs8 recording, on 457.9375 MHz unless another channel is given:
//!   cargo run --release --example eot -- capture.cs8 FC_MHz FS [CHANNEL_MHz]
use sdretriever_dsp::eot::{CHANNEL_HZ, report};
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let channel = a.get(3).map_or(CHANNEL_HZ, |c| c.parse::<f64>().unwrap() * 1e6);
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match report(&iq, fs, channel - fc * 1e6) {
        Some(r) => {
            for u in &r.units {
                println!("{u:?}");
            }
            println!("{} packets in {:.1} s", r.packets, r.seconds);
        }
        None => println!("no end-of-train device"),
    }
}
