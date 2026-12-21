//! Zigbee and Thread networks in a cs8 recording from the 2.4 GHz band (every channel inside it):
//!   cargo run --release --example wpan -- capture.cs8 FC_MHz [FS]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::wpan;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fc: f64 = a[1].parse::<f64>().unwrap() * 1e6;
    let fs: f64 = a.get(2).map_or(20e6, |s| s.parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let r = wpan::report(&iq, fs, fc);
    println!("{:.2} s in {} ms: {} frames", iq.len() as f64 / fs, t.elapsed().as_millis(), r.as_ref().map_or(0, |r| r.packets));
    for n in r.iter().flat_map(|r| &r.networks) {
        println!("  {} {:04X} channel {} name {:?} joinable {:?} {} frames {:.0} dB from {}", n.kind.unwrap_or("802.15.4"), n.pan, n.channel, n.name, n.joinable, n.packets, n.snr_db, n.nodes.join(" "));
    }
}
