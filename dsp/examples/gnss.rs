//! GPS, Galileo and BeiDou satellites in a cs8 recording of L1 (1575.42 MHz, 2 MHz of it and more, 55 ms):
//!   cargo run --release --example gnss -- capture.cs8 FC_MHz FS
//! or a synthetic stretch of the demo's sky:
//!   cargo run --release --example gnss -- --synth out.cs8 FC_MHz FS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::gnss::{L1_HZ, sky};
use sdretriever_dsp::wasm::synth_gnss;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let p = |i: usize| a[i].parse::<f64>().unwrap();
    if a[0] == "--synth" {
        let (fc, fs) = (p(2), p(3));
        std::fs::write(&a[1], synth_gnss(fs, L1_HZ - fc * 1e6, 0.1, 0.0, 1)).unwrap();
        return;
    }
    let (fc, fs) = (p(1), p(2));
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match sky(&iq, fs, L1_HZ - fc * 1e6) {
        Some(sky) if !sky.satellites.is_empty() => {
            for s in &sky.satellites {
                println!("{}{:02}: {:.1} dB-Hz, carrier {:+.0} Hz", s.system.letter(), s.prn, s.cn0_db, s.offset_hz);
            }
        }
        Some(_) => println!("no satellites"),
        None => println!("too short or too narrow for L1"),
    }
}
