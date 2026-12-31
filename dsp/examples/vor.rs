//! VOR, ILS or another navigation beacon from a narrow cs8 recording (a long capture around the beacon). MHz is the
//! recording's centre, and tells which kinds of beacon may be there; without it, VOR and localizers:
//!   cargo run --release --example vor -- capture.cs8 FS [MHz]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::vor::{report_of, Service};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs: f64 = a[1].parse().unwrap();
    let service = a.get(2).map_or(Some(Service::Vhf), |mhz| Service::at(mhz.parse::<f64>().unwrap() * 1e6)).expect("no beacons there");
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let peak = iq.iter().map(|v| v.re.abs().max(v.im.abs())).fold(0f32, f32::max);
    let rms = (iq.iter().map(|v| v.norm_sqr()).sum::<f32>() / iq.len() as f32).sqrt();
    println!("{:.1} s at {fs} S/s, peak {peak:.3}, rms {rms:.4}", iq.len() as f64 / fs);
    match report_of(service, &iq, fs, 0.0, fs / 2.0) {
        None => println!("no carrier ({} ms)", t.elapsed().as_millis()),
        Some(r) => println!("{r:#?}\n({} ms)", t.elapsed().as_millis()),
    }
}
