//! DME or TACAN pulse pairs in a cs8 recording, on the 1 MHz channel nearest the frequency given:
//!   cargo run --release --example dme -- capture.cs8 FC_MHz FS CHANNEL_MHz
//! or a synthetic beacon (pairs `SPACING_US` apart, 2700 a second; `--tacan` adds the bearing signal):
//!   cargo run --release --example dme -- --synth out.cs8 FC_MHz FS CHANNEL_MHz SPACING_US [--tacan]
use rustfft::num_complex::Complex32;
use sdretriever_dsp::dme::{report, synth};
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let p = |i: usize| a[i].parse::<f64>().unwrap();
        let (fc, fs, f, spacing) = (p(2), p(3), p(4), p(5));
        let iq = synth(fs, (f - fc) * 1e6, 1.5, spacing, 3.5, 2700.0, a.get(6).is_some_and(|x| x == "--tacan"), 0.03, 20.0, 1);
        let cs8: Vec<u8> = iq.iter().flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]).collect();
        std::fs::write(&a[1], cs8).unwrap();
        return;
    }
    let (fc, fs, f): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    match report(&iq, fs, fc * 1e6, (f - fc) * 1e6) {
        Some(r) => println!(
            "{} {}{}: {} pairs ({:.0}/s) {:.1} µs apart, {}{}",
            if r.tacan { "TACAN" } else { "DME" },
            r.channel,
            r.mode,
            r.pairs,
            r.rate,
            r.spacing_us,
            if r.reply { "beacon replies" } else { "aircraft asking" },
            r.paired_hz.map_or(String::new(), |hz| format!(", paired with {:.2} MHz", hz / 1e6))
        ),
        None => println!("no DME pulse pairs"),
    }
}
