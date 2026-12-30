//! Distress beacons on 406 MHz in a cs8 recording:
//!   cargo run --release --example sarsat -- capture.cs8 FC_MHz FS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::sarsat::Listener;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs: f64 = a[2].parse().unwrap();
    let mut l = Listener::new(fs, a[1].parse::<f64>().unwrap() * 1e6);
    let t = std::time::Instant::now();
    let bytes = std::fs::read(&a[0]).unwrap();
    // and some silence, for a burst that the recording ends in
    for piece in bytes.chunks((fs / 2.0) as usize * 2).map(cs8_to_complex).chain([vec![Default::default(); (fs / 2.0) as usize]]) {
        l.push(&piece);
    }
    for b in &l.summary.beacons {
        println!("{:7.1} s {:.4} MHz {:.0} dB, {} times: {:?}", b.last_s, b.hz / 1e6, b.db, b.bursts, b.beacon);
    }
    println!("{:.1} s, {} bursts, read in {} ms", l.seconds(), l.summary.bursts, t.elapsed().as_millis());
}
