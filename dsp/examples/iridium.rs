//! Iridium's ring alerts in a cs8 recording, around the frequency given (1626.27 MHz for the ring alert channel; a
//! pass moves it by up to ±37 kHz):
//!   cargo run --release --example iridium -- capture.cs8 FC_MHz FS CHANNEL_MHz
//! or a synthetic stretch of them:
//!   cargo run --release --example iridium -- --synth out.cs8 FC_MHz FS DOPPLER_HZ
use rustfft::num_complex::Complex32;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::iridium::{CHANNEL_HZ, report, synth};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let p = |i: usize| a[i].parse::<f64>().unwrap();
        let (fc, fs, doppler) = (p(2), p(3), p(4));
        let iq = synth(fs, CHANNEL_HZ - fc * 1e6, 1.5, doppler, 0.03, 20.0, 1);
        let cs8: Vec<u8> = iq.iter().flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]).collect();
        std::fs::write(&a[1], cs8).unwrap();
        return;
    }
    let (fc, fs, f): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    match report(&iq, fs, (f - fc) * 1e6) {
        Some(r) => {
            println!("{} bursts, {} ring alerts, {} pages", r.bursts, r.frames, r.pages);
            for s in &r.satellites {
                let alt = s.altitude_km.map_or(String::new(), |h| format!(", {h:.0} km up"));
                println!("  satellite {}: beams {:?}, {} alerts{alt}", s.id, s.beams, s.frames);
            }
        }
        None => println!("no Iridium"),
    }
}
