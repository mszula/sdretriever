//! NAVTEX and the other broadcasts of maritime safety information in a cs8 recording, every channel in it at once:
//!   cargo run --release --example navtex -- capture.cs8 FC_MHz FS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::navtex::Listener;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, fc);
    let mut before = Vec::new();
    // a quarter of a second at a time, as the radio worker gets it, and every station as it comes
    for c in iq.chunks((fs / 4.0) as usize) {
        l.push(c);
        for s in l.summary.on_air.iter().filter(|s| !before.contains(&s.hz)) {
            println!("{:7.2} s: a station on {} kHz, {:+.0} Hz off", l.seconds(), s.hz / 1e3, s.off_hz);
        }
        before = l.summary.on_air.iter().map(|s| s.hz).collect();
    }
    println!("{:.1} s in {} ms", l.seconds(), t.elapsed().as_millis());
    for m in &l.summary.messages {
        let how = if m.whole { "whole" } else if m.open { "still coming" } else { "a part" };
        println!("\n{} on {} kHz at {:.1} s, {how}, {} of {} characters lost\n{}", m.id.as_deref().unwrap_or("no name"), m.hz / 1e3, m.at_s, m.lost, m.chars, m.text);
    }
}
