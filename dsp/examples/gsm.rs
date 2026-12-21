//! A GSM broadcast carrier from a cs8 recording: BSIC, frame number, System Information (MCC, MNC, LAC, CI, neighbours):
//!   cargo run --release --example gsm -- capture.cs8 FC_MHz FS CARRIER_MHz
//! or the demo cell, to try the chain end to end:
//!   cargo run --release --example gsm -- --synth out.cs8 FS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::gsm::{arfcn, demo_cell, report, synth_capture};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let fs: f64 = a[2].parse().unwrap();
        let x = synth_capture(&demo_cell(), 51 * 1000 - 3, 2.0, fs, 250e3, 5.0, 0.1, 3);
        let cs8: Vec<u8> = x.iter().flat_map(|v| [(v.re * 128.0).round() as i8 as u8, (v.im * 128.0).round() as i8 as u8]).collect();
        std::fs::write(&a[1], cs8).unwrap();
        return;
    }
    let (fc, fs, f): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let r = report(&iq, fs, (f - fc) * 1e6);
    println!("ARFCN {:?} ({} ms)\n{r:#?}", arfcn(f * 1e6), t.elapsed().as_millis());
}
