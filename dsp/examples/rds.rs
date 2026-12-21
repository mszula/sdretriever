//! RDS from a cs8 capture, as JSON per station:
//!   cargo run --release --example rds -- capture.cs8 FC_MHz FS STATION_MHz [STATION_MHz ...]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::fm::mpx_of;
use sdretriever_dsp::rds::{Accumulator, decode_mpx};

fn main() {
    let mut a = std::env::args().skip(1);
    let path = a.next().expect("cs8 file");
    let fc: f64 = a.next().expect("centre, MHz").parse().unwrap();
    let fs: f64 = a.next().expect("sample rate, Hz").parse().unwrap();
    let mut iq = cs8_to_complex(&std::fs::read(path).unwrap());
    // HackRF's DC spike
    let mean = iq.iter().sum::<rustfft::num_complex::Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    for station in a {
        let f: f64 = station.parse().unwrap();
        let t = std::time::Instant::now();
        let (mpx, fs_mpx, power) = mpx_of(&iq, fs, (f - fc) * 1e6);
        let d = decode_mpx(&mpx, fs_mpx);
        let mut acc = Accumulator::new();
        acc.add(&d.groups);
        let out = serde_json::json!({
            "mhz": f,
            "pilot_hz": d.pilot_hz,
            "pilot_snr_db": d.pilot_snr_db,
            "power_db": 10.0 * power.log10(),
            "bits": d.bits,
            "blocks": d.blocks,
            "groups": d.groups.len(),
            "station": acc.station(),
            "ms": t.elapsed().as_millis(),
        });
        println!("{out}");
    }
}
