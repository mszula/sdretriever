//! APRS packets from a cs8 recording around 144.800 MHz:
//!   cargo run --release --example aprs -- capture.cs8 FC_MHz FS [CHANNEL_MHz]
//! or the demo's stations, to try the chain end to end:
//!   cargo run --release --example aprs -- --synth out.cs8 FC_MHz FS SECONDS
use sdretriever_dsp::aprs::{FREQ_HZ, Listener, synth_capture};
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let (fc, fs, secs): (f64, f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap(), a[4].parse().unwrap());
        std::fs::write(&a[1], synth_capture(50.1, 18.5, 0.0, secs, fs, FREQ_HZ - fc * 1e6, 1)).unwrap();
        return;
    }
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let channel = a.get(3).map(|s| s.parse::<f64>().unwrap() * 1e6).unwrap_or(FREQ_HZ);
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, channel - fc * 1e6);
    for chunk in iq.chunks(1 << 18) {
        l.push(chunk);
    }
    println!("{:.1} s, {} packets ({} ms)", l.seconds(), l.stations.packets, t.elapsed().as_millis());
    for h in &l.stations.log {
        let p = &h.packet;
        let pos = match (p.lat, p.lon) {
            (Some(la), Some(lo)) => format!(" {la:.4} {lo:.4}"),
            _ => String::new(),
        };
        println!("{:7.2} s  {}>{}{}{}  [{}]{}  {}", h.t, p.source, p.dest, if p.path.is_empty() { "" } else { "," }, p.path.join(","), p.kind, pos, p.raw);
    }
}
