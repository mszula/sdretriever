//! Wenet, the pictures of radio amateurs' balloons, in a cs8 recording; each picture is written to wenet-<n>.ppm:
//!   cargo run --release --example wenet -- capture.cs8 FC_MHz FS CHANNEL_MHz
//! or the demo's balloon, to try the chain end to end (100 kHz above the centre):
//!   cargo run --release --example wenet -- --synth out.cs8 FS SECONDS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::wenet::{Decoder, synth_capture};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let (fs, secs): (f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap());
        let byte = |v: f32| (v * 128.0).round() as i8 as u8;
        let x = synth_capture(50.1, 18.5, 600.0, secs, fs, 100e3, 0.03, 1);
        std::fs::write(&a[1], x.iter().flat_map(|v| [byte(v.re), byte(v.im)]).collect::<Vec<u8>>()).unwrap();
        return;
    }
    let (fc, fs, f): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut d = Decoder::new(fs, (f - fc) * 1e6);
    for piece in iq.chunks(1 << 18) {
        for (at, frame) in d.push(piece) {
            println!("{at:7.1} s {frame:?}");
        }
    }
    println!("{:.1} s, {} packets ({} ms)", iq.len() as f64 / fs, d.packets, t.elapsed().as_millis());
    d.texts.iter().for_each(|t| println!("  \"{t}\""));
    for p in d.album.about() {
        println!("{}: {}x{}, {} packets, {:.1}-{:.1} s, whole: {}", p.callsign, p.width, p.height, p.packets, p.at_s, p.last_s, p.whole);
        let mut out = format!("P6\n{} {}\n255\n", p.width, p.height).into_bytes();
        out.extend(d.album.rgba(p.id).unwrap().chunks_exact(4).flat_map(|v| [v[0], v[1], v[2]]));
        std::fs::write(format!("wenet-{}.ppm", p.id), out).unwrap();
    }
}
