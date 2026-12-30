//! Radiofax in a cs8 recording: the charts on the given channels, each written as a PGM picture beside the recording:
//!   cargo run --release --example fax -- capture.cs8 FC_MHz FS CHANNEL_kHz...
//! With `demo` for the file, two minutes of the demo's station.
use sdretriever_dsp::fax::{DEMO, DEMO_HZ, Listener, Transmitter};
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let name = a[0].as_str();
    let mut l;
    if name == "demo" {
        let fs = 48e3;
        l = Listener::new(fs, DEMO_HZ, &[DEMO_HZ]);
        l.push(&Transmitter::new(DEMO, fs, 0.0, 0.0).next(120.0));
    } else {
        let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
        let channels: Vec<f64> = a[3..].iter().map(|c| c.parse::<f64>().unwrap() * 1e3).collect();
        l = Listener::new(fs, fc * 1e6, &channels);
        for part in std::fs::read(name).unwrap().chunks(fs as usize * 2) {
            l.push(&cs8_to_complex(part));
        }
    }
    for p in l.summary().pictures {
        println!("{p:?}");
        let Some(grey) = l.image(p.id) else { continue };
        let mut out = format!("P5\n{} {}\n255\n", p.width, p.lines).into_bytes();
        out.extend(&grey);
        std::fs::write(format!("{name}-{}.pgm", p.id), out).unwrap();
    }
}
