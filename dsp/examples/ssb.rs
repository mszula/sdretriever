//! Voices in single sideband in a cs8 capture, searched for over the whole of it in pieces of a few seconds, in targets as
//! wide as the steps of a HackRF's sweep:
//!   cargo run --release --example ssb -- FILE.cs8 14.02 2e6 [SECONDS]
use sdretriever_dsp::filter::cs8_to_complex;

const STEP_HZ: f64 = 78e3;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (center_hz, fs): (f64, f64) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap());
    let seconds: f64 = a.get(3).map_or(5.0, |s| s.parse().unwrap());
    let cs8 = std::fs::read(&a[0]).unwrap();
    for (i, piece) in cs8.chunks(2 * (fs * seconds) as usize).enumerate() {
        let iq = cs8_to_complex(piece);
        let mut offset = -0.45 * fs;
        while offset < 0.45 * fs {
            if let Some(r) = sdretriever_dsp::ssb::report(&iq, fs, offset, STEP_HZ, |at| (at - offset).abs() <= STEP_HZ / 2.0) {
                let at = (center_hz + r.dial_hz) / 1e6;
                println!("{:5.1} s  {at:.5} MHz {}  pitch {:3.0} Hz, {} moments ({:.0}%), fit {:.2}, {:.0} dB", i as f64 * seconds, r.sideband, r.pitch_hz, r.frames, 100.0 * r.voiced, r.fit, r.snr_db);
            }
            offset += STEP_HZ;
        }
    }
}
