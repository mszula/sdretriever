//! CDR, China's digital radio in the FM band, in a cs8 recording: around an FM station OFFSET_HZ from the centre, or at
//! every 100 kHz of the recording with `scan`:
//!   cargo run --release --example cdr -- capture.cs8 FS OFFSET_HZ [SECONDS]
//!   cargo run --release --example cdr -- capture.cs8 FS scan [SECONDS]
use sdretriever_dsp::cdr::report;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs: f64 = a[1].parse().unwrap();
    let mut raw = std::fs::read(&a[0]).unwrap();
    if let Some(s) = a.get(3) {
        raw.truncate((s.parse::<f64>().unwrap() * fs) as usize * 2);
    }
    let iq = cs8_to_complex(&raw);
    let side = (0.5 * fs / 100e3) as i32;
    let every = (-side..=side).map(|k| k as f64 * 100e3);
    let offsets = if a[2] == "scan" { every.collect() } else { vec![a[2].parse().unwrap()] };
    for off in offsets {
        let t = std::time::Instant::now();
        let found = report(&iq, fs, off);
        let ms = t.elapsed().as_millis();
        let Some(r) = found else {
            println!("{off:+.0} Hz: no CDR ({ms} ms)");
            continue;
        };
        println!(
            "{:+.0} Hz: mode {}, spectrum {}, {} kHz, {} {}, {} bit/s, subframes {}/{}, {:.1} dB ({ms} ms)",
            r.freq_offset_hz, r.mode, r.spectrum, r.bandwidth_hz / 1000, r.modulation, r.code_rate, r.bit_rate,
            r.subframes, r.subframes_total, r.snr_db,
        );
        println!("  {:?}, neighbours {:?}", r.network, r.neighbours);
        for p in &r.programmes {
            println!("  {p:?}");
        }
    }
}
