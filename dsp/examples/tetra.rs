//! TETRA cell identity from a cs8 recording:
//!   cargo run --release --example tetra -- capture.cs8 FC_MHz FS CARRIER_MHz
//! or a synthetic downlink (the demo's cell) to check the decoders against each other:
//!   cargo run --release --example tetra -- --synth out.cs8 FC_MHz FS CARRIER_MHz SECONDS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::tetra::{analyse, demo_cell, synth_capture, to_tetra_rate};
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let (fc, fs, f): (f64, f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap(), a[4].parse().unwrap());
        let secs: f64 = a[5].parse().unwrap();
        std::fs::write(&a[1], synth_capture(&demo_cell(), secs, fs, (f - fc) * 1e6, 11)).unwrap();
        return;
    }
    let (fc, fs, f): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    let t = std::time::Instant::now();
    let (bursts, phase) = analyse(&to_tetra_rate(&iq, fs, (f - fc) * 1e6));
    let good: Vec<_> = bursts.iter().filter(|b| b.bsch.is_some()).collect();
    println!("{f:.4} MHz: median phase error {phase:.1}°, sync bursts {}, BSCH with a good CRC {} ({} ms)", bursts.len(), good.len(), t.elapsed().as_millis());
    for b in bursts.iter().take(6) {
        println!("   t={:6.3} s  y errors {}, CRC {}", b.at_s, b.y_errors, if b.bsch.is_some() { "OK" } else { "bad" });
    }
    if let Some(g) = good.first().and_then(|b| b.bsch.as_ref()) {
        println!("   MCC {}, MNC {} (0x{:04X}), colour {}, system code {}", g.mcc, g.mnc, g.mnc, g.colour, g.system_code);
        println!("   slot/frame/multiframe: {}", good.iter().take(8).map(|b| { let x = b.bsch.as_ref().unwrap(); format!("{}/{}/{}", x.timeslot, x.frame, x.multiframe) }).collect::<Vec<_>>().join(", "));
    }
    let ok2 = bursts.iter().filter(|b| b.block2_ok).count();
    println!("   block 2: good CRC {ok2}/{}", good.len());
    if let Some(s) = bursts.iter().find_map(|b| b.sysinfo.clone()) {
        println!("   SYSINFO: main carrier {} → {:.5} MHz, uplink {:?} MHz, LA {}, classes 0x{:04X}, max {} dBm, access {} dBm", s.main_carrier, s.downlink_mhz, s.uplink_mhz, s.location_area, s.subscriber_classes, s.max_power_dbm, s.rxlev_min_dbm);
        println!("      services: {}", s.services.join(", "));
    }
}
