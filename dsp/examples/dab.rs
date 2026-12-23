//! DAB ensemble and stations from a cs8 capture at 2.048 MS/s centred on the ensemble:
//!   cargo run --release --example dab -- capture.cs8
//! The demo's ensemble to a file (Mux Próba demo, 1 s, 3.3 kHz off):
//!   cargo run --release --example dab -- --synth out.cs8
use sdretriever_dsp::dab::{FS, demo_ensemble, report, synth_capture};
use sdretriever_dsp::filter::cs8_to_complex;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        std::fs::write(&a[1], synth_capture(&demo_ensemble(), 0.0, 3_300.0, 0.03, 1.0, 1)).unwrap();
        return;
    }
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let t = std::time::Instant::now();
    let Some(r) = report(&iq, FS, 0.0) else {
        println!("no null symbols: not DAB ({} ms)", t.elapsed().as_millis());
        return;
    };
    println!(
        "{} frames, null {:.1} dB, offset {:+.0} Hz, FIBs {}/{} good, {} ms",
        r.frames,
        r.null_db,
        r.freq_offset_hz,
        r.fibs_ok,
        r.fibs,
        t.elapsed().as_millis()
    );
    println!("ensemble {:?} {:?} ({:?})", r.ensemble_id, r.ensemble, r.ensemble_short);
    let tii: Vec<String> = r.tii.iter().map(|t| format!("{}-{} ({:+.1} dB)", t.main, t.sub, t.db)).collect();
    println!("TII {}", if tii.is_empty() { "none".to_string() } else { tii.join(", ") });
    for s in &r.services {
        println!("  {} {:?} ({:?}) {:?} subch {:?} {:?} kb/s", s.sid, s.label, s.short, s.kind, s.subchannel, s.bitrate_kbps);
    }
}
