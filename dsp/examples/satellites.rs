//! The satellites of 137 MHz in a cs8 recording: Meteor-M's LRPT and Orbcomm, on the channel given (the Doppler shift
//! may have taken them a few kHz off it):
//!   cargo run --release --example satellites -- capture.cs8 FC_MHz FS CHANNEL_MHz
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::{meteor, orbcomm};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs, f): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let off = (f - fc) * 1e6;
    match meteor::report(&iq, fs, off) {
        Some(r) => println!("Meteor LRPT: {r:?}"),
        None => println!("no LRPT"),
    }
    match orbcomm::report(&iq, fs, off) {
        Some(r) => println!("Orbcomm: {r:?}"),
        None => println!("no Orbcomm"),
    }
}
