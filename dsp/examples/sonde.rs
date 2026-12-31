//! Radiosondes (RS41, DFM, M10, M20) and radio amateurs' balloons (Horus, and Wenet, whose pictures wenet.rs saves) in a cs8
//! recording:
//!   cargo run --release --example sonde -- capture.cs8 FC_MHz FS CHANNEL_MHz
//! or the demo's sondes, to try the chain end to end (an RS41 100 kHz below the centre, a DFM-09 100 kHz above, and a
//! balloon in the middle):
//!   cargo run --release --example sonde -- --synth out.cs8 FS SECONDS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::sonde::Listener;
use sdretriever_dsp::{dfm, horus, rs41};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let (fs, secs): (f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap());
        let x = rs41::synth_capture(50.1, 18.5, 600.3, secs, fs, -100e3, 0.03, 1);
        let y = dfm::synth_capture(50.1, 18.5, 600.3, secs, fs, 100e3, 0.03, 2);
        let z = horus::synth_capture(50.1, 18.5, 599.8, secs, fs, 0.0, 0.03, 3);
        let byte = |v: f32| (v * 128.0).round() as i8 as u8;
        let cs8: Vec<u8> = x.iter().zip(&y).zip(&z).map(|((p, q), r)| p + q + r).flat_map(|v| [byte(v.re), byte(v.im)]).collect();
        std::fs::write(&a[1], cs8).unwrap();
        return;
    }
    let (fc, fs, f): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, (f - fc) * 1e6);
    for chunk in iq.chunks(1 << 18) {
        l.push(chunk);
    }
    println!("{:.1} s, {} frames ({} ms)", l.seconds(), l.frames, t.elapsed().as_millis());
    if let Some(kind) = l.unnamed() {
        println!("a {kind} that has not said its serial number yet");
    }
    for s in &l.sondes {
        println!("{} {}: {} frames, {:.1}-{:.1} s", s.model.as_deref().unwrap_or(s.kind), s.serial, s.frames, s.first_s, s.last_s);
        println!("  {:?}", s.last);
        if let Some((lat, lon)) = s.landing {
            println!("  comes down near {lat:.4} {lon:.4}");
        }
        for (lat, lon, alt) in &s.trail {
            println!("  {lat:.5} {lon:.5} {alt:.0} m");
        }
    }
}
