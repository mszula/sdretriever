//! The pictures in what somebody sends as sound (SSTV), from a cs8 capture or the demo's sender, saved as PPM:
//!   cargo run --release --example sstv -- FILE.cs8 RATE_MSPS OFFSET_HZ [nfm|usb|lsb|am]
//!   cargo run --release --example sstv -- demo "Martin 1"
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::receiver::{Mode, Receiver, Squelch};
use sdretriever_dsp::sstv::{Decoder, Transmitter};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let demo = a[0] == "demo";
    let (iq, fs, offset, mode) = if demo {
        let fs = 240e3;
        (Transmitter::new(&a[1], true, fs, 50e3, 1.0).next(300 * fs as usize), fs, 50e3, "nfm")
    } else {
        let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
        (iq, a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap(), a.get(3).map_or("nfm", |m| m.as_str()))
    };
    let mode = Mode::parse(mode).expect("nfm, usb, lsb or am");
    let wide = if matches!(mode, Mode::Usb | Mode::Lsb) { 2_800.0 } else { 12_500.0 };
    let mut rx = Receiver::new(fs, offset, mode, wide, Squelch::Off);
    let mut d = Decoder::new(rx.audio_rate);
    for piece in iq.chunks(1 << 18) {
        d.push(&rx.process(piece));
    }
    d.end();
    println!("{:.1} s", iq.len() as f64 / fs);
    for (p, rgba) in d.take() {
        let name = format!("sstv{}.ppm", p.id);
        let mut out = format!("P6 {} {} 255\n", p.width, p.height).into_bytes();
        out.extend(rgba.chunks_exact(4).flat_map(|c| &c[..3]));
        std::fs::write(&name, out).unwrap();
        println!("{p:?} in {name}");
    }
}
