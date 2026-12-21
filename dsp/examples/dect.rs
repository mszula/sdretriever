//! DECT base identity from a cs8 recording:
//!   cargo run --release --example dect -- capture.cs8 FC_MHz CARRIER_MHz FS
//! or a synthetic base (the demo's) to check the decoders against each other:
//!   cargo run --release --example dect -- --synth out.cs8 FC_MHz CARRIER_MHz FS SECONDS
use sdretriever_dsp::dect::{demo_base, report, synth_capture};
use sdretriever_dsp::filter::cs8_to_complex;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let (fc, f, fs): (f64, f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap(), a[4].parse().unwrap());
        std::fs::write(&a[1], synth_capture(&demo_base(), a[5].parse().unwrap(), fs, (f - fc) * 1e6, 4)).unwrap();
        return;
    }
    let (fc, f, fs): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    let t = std::time::Instant::now();
    match report(&iq, fs, (f - fc) * 1e6) {
        None => println!("no base synchronisation fields ({} ms)", t.elapsed().as_millis()),
        Some(r) => {
            println!("{:.2} s; base sync fields {}, A-fields with a good R-CRC {}/{} ({} ms)", r.seconds, r.syncs, r.crc_ok, r.syncs, t.elapsed().as_millis());
            println!("A-field types (TA): {:?}", r.tails);
            for b in r.bases {
                println!("  RFPI {}  (class {}, EMC 0x{:04X}, FPN 0x{:X}, RPN {})  [{}×, {}]", b.rfpi, b.ari_class, b.emc, b.fpn, b.rpn, b.count, if b.crc_ok { "CRC OK" } else { "repetition" });
            }
        }
    }
}
