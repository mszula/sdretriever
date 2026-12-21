//! AM channels in a cs8 recording: is it speech, and is the carrier keyed or steady:
//!   cargo run --release --example am -- capture.cs8 FC_MHz FS CHANNEL_MHz...
//! or a synthetic keyed voice channel:
//!   cargo run --release --example am -- --synth out.cs8 FC_MHz FS CHANNEL_MHz SECONDS
use sdretriever_dsp::am::{analyse, synth_capture};
use sdretriever_dsp::filter::cs8_to_complex;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let (fc, fs, f, secs): (f64, f64, f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap());
        std::fs::write(&a[1], synth_capture(fs, (f - fc) * 1e6, secs, 2.0, 1.5, 3.0, 5)).unwrap();
        return;
    }
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    for f in a[3..].iter().map(|v| v.parse::<f64>().unwrap()) {
        match analyse(&iq, fs, (f - fc) * 1e6) {
            Some(r) => println!(
                "{f:.4} MHz: {}, carrier up {:.0}% of the time, modulation {:.0}%, rhythm {:.2}",
                if r.speech { "speech" } else { "no speech" },
                r.carrier_share * 100.0,
                r.modulation * 100.0,
                r.rhythm
            ),
            None => println!("{f:.4} MHz: too short"),
        }
    }
}
