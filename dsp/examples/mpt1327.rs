//! The control channel of an MPT 1327 trunked network in a cs8 recording:
//!   cargo run --release --example mpt1327 -- capture.cs8 FC_MHz FS CHANNEL_MHz
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::mpt1327::report;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs, channel): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match report(&iq, fs, (channel - fc) * 1e6) {
        Some(r) => println!("system {}, {} slots in {:.1} s, calls sent to channels {:?}", r.system, r.slots, r.seconds, r.channels),
        None => println!("no control channel"),
    }
}
