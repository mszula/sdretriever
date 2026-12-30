//! SafetyNET over Inmarsat-C in a cs8 recording, every common channel in it at once:
//!   cargo run --release --example inmarsat -- capture.cs8 FC_MHz FS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::inmarsat::Listener;

const REGIONS: [&str; 4] = ["Atlantic West", "Atlantic East", "Pacific", "Indian Ocean"];

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, fc);
    let region = |r: Option<u8>| r.map_or("an unknown region", |r| REGIONS[r as usize & 3]);
    let mut frames = 0;
    // a quarter of a second at a time, as the radio worker gets it, and every frame as it comes
    for c in iq.chunks((fs / 4.0) as usize) {
        l.push(c);
        let now = l.summary.on_air.iter().map(|c| c.frames).sum();
        if now != frames {
            for c in &l.summary.on_air {
                println!("{:7.2} s: {}, {:.2} MHz {:+.0} Hz, {:.1} dB, {} frames read, {} lost", l.seconds(), region(c.region), c.hz / 1e6, c.off_hz, c.db, c.frames, c.lost);
            }
        }
        frames = now;
    }
    println!("{:.1} s in {} ms", l.seconds(), t.elapsed().as_millis());
    for m in &l.summary.messages {
        let how = if m.whole { "whole" } else { "a part" };
        println!("\n{} {} ({}) from {} at {:.1} s, {how}, for {:?}\n{}", m.kind, m.id, m.priority, region(m.region), m.at_s, m.area, m.text);
    }
}
