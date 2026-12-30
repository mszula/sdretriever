//! The time that WWV or WWVH gives, from a cs8 capture of more than a minute:
//!   cargo run --release --example wwv -- FILE.cs8 RATE_MSPS OFFSET_HZ
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::receiver::{Mode, Receiver, Squelch};
use sdretriever_dsp::wwv::Decoder;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cs8 = std::fs::read(&a[0]).unwrap();
    let fs = a[1].parse::<f64>().unwrap() * 1e6;
    let mut rx = Receiver::new(fs, a[2].parse().unwrap(), Mode::Am, 8_000.0, Squelch::Off);
    let mut decoder = Decoder::new(rx.audio_rate);
    let second = 2 * fs as usize;
    println!("{:.1} s", cs8.len() as f64 / second as f64);
    for (s, x) in cs8.chunks(second).enumerate() {
        if let Some(t) = decoder.push(&rx.process(&cs8_to_complex(x))) {
            println!("{:4} s: {t:?}", s + 1);
        }
    }
}
