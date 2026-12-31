//! Geostationary weather satellites on 1.69 GHz in a cs8 recording: GOES's HRIT, Elektro-L's LRIT and HRIT, GK-2A's LRIT.
//! Says what came and how much faster than the radio it was read, and with a directory writes the pictures there (PGM):
//!   cargo run --release --example geosat -- capture.cs8 FC_MHz FS CHANNEL_MHz [DIR]
//! or the same with a made-up satellite (goes, elektro, elektro_hrit or gk2a) instead of a recording:
//!   cargo run --release --example geosat -- synth goes FS SECONDS [DIR]
use std::time::{Duration, Instant};

use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::geosat::{Listener, Sender, Transmitter};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize| a[i].parse::<f64>().unwrap();
    let mut spent = Duration::ZERO;
    let (rx, fs) = if a[0] == "synth" {
        let sender = match a[1].as_str() {
            "goes" => Sender::Goes,
            "elektro" => Sender::ElektroLrit,
            "elektro_hrit" => Sender::ElektroHrit,
            "gk2a" => Sender::Gk2a,
            other => panic!("no satellite is called {other}"),
        };
        let fs = number(2);
        let mut tx = Transmitter::new(sender, fs, 20e3, 0.15, 1);
        let mut rx = Listener::new(fs, 0.0);
        for _ in 0..(10.0 * number(3)) as usize {
            let x = tx.next((fs / 10.0) as usize);
            let t = Instant::now();
            rx.push(&x);
            spent += t.elapsed();
        }
        (rx, fs)
    } else {
        let (fc, fs, f) = (number(1), number(2), number(3));
        let bytes = std::fs::read(&a[0]).unwrap();
        let mut rx = Listener::new(fs, (f - fc) * 1e6);
        let t = Instant::now();
        bytes.chunks(1 << 18).for_each(|b| {
            rx.push(&cs8_to_complex(b));
        });
        spent = t.elapsed();
        (rx, fs)
    };
    let s = rx.summary();
    println!("{:.1} s at {:.2} MS/s, read {:.1} times faster than it comes", s.seconds, fs / 1e6, s.seconds / spent.as_secs_f64());
    println!("{:?} from {:?} (spacecraft {:?}), MER {:?} dB", s.mode, s.satellite, s.spacecraft, s.mer_db);
    println!("{} frames ({} of fill), {} octets put right, {} packets, {} broken", s.frames, s.fill, s.corrected, s.packets, s.broken);
    s.products.iter().for_each(|p| println!("  {p:?}"));
    s.texts.iter().for_each(|t| println!("  {}: {:?}", t.name, t.text));
    for p in &rx.files.pictures {
        println!("  picture {} {:?}: {} x {}, {} of {} lines", p.id, p.product, p.width, p.height, p.lines, p.sent_height);
        if let Some(dir) = a.get(4) {
            let pgm = [format!("P5\n{} {}\n255\n", p.width, p.height).as_bytes(), p.grey()].concat();
            std::fs::write(format!("{dir}/{}.pgm", p.id), pgm).unwrap();
        }
    }
}
