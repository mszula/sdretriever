//! Bluetooth Classic connections in a cs8 recording from the 2.4 GHz band (every channel inside it):
//!   cargo run --release --example btc -- capture.cs8 FC_MHz [FS [SECONDS]]
//! Addresses are not printed: connections are numbered instead. With SECONDS the recording is cut into pieces that long.
use sdretriever_dsp::btc;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fc: f64 = a[1].parse::<f64>().unwrap() * 1e6;
    let fs: f64 = a.get(2).map_or(20e6, |s| s.parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let piece = a.get(3).map_or(iq.len(), |s| (s.parse::<f64>().unwrap() * fs) as usize);
    let mut seen: Vec<u32> = Vec::new();
    for (i, x) in iq.chunks(piece).filter(|x| x.len() * 2 > piece).enumerate() {
        let t = std::time::Instant::now();
        let r = btc::report(x, fs, fc);
        let ms = t.elapsed().as_millis();
        let (packets, channels, inquiry) = r.as_ref().map_or((0, 0, false), |r| (r.packets, r.channels_heard, r.inquiry));
        println!("piece {i}, {:.2} s in {ms} ms: {packets} packets on {channels} channels{}", x.len() as f64 / fs, if inquiry { ", somebody is looking for devices" } else { "" });
        for p in r.iter().flat_map(|r| &r.piconets) {
            let n = seen.iter().position(|&l| l == p.lap).unwrap_or_else(|| {
                seen.push(p.lap);
                seen.len() - 1
            });
            println!("  connection {n}: {} packets on {} channels, UAP {}, {}, {:.0} dB, {:.3}–{:.3} s", p.packets, p.channels.len(), if p.uap.is_some() { "settled" } else { "open" }, p.kind.unwrap_or("kind unknown"), p.snr_db, p.first_s, p.last_s);
        }
    }
}
