//! Which ships signed what they said on an inland waterway (ATIS), from a cs8 capture:
//!   cargo run --release --example atis -- FILE.cs8 RATE_MSPS OFFSET_HZ
use sdretriever_dsp::atis::Decoder;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::receiver::{Mode, Receiver, Squelch};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mut rx = Receiver::new(a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap(), Mode::Nfm, 16_000.0, Squelch::Off);
    let mut decoder = Decoder::new(rx.audio_rate);
    let sound = rx.process(&iq);
    println!("{:.1} s of sound at {:.0} Hz", sound.len() as f64 / rx.audio_rate, rx.audio_rate);
    for s in decoder.push(&sound) {
        println!("{}", s.id);
    }
}
