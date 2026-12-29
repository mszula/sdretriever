//! Analogue video in a cs8 recording: broadcast TV in AM or a camera in FM, OFFSET_HZ from the centre and WIDTH_HZ wide.
//! It prints the standard; the picture is `picture`'s:
//!   cargo run --release --example video -- capture.cs8 FS OFFSET_HZ WIDTH_HZ
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::video::report;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs: f64 = a[1].parse().unwrap();
    let (offset, width): (f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match report(&iq, fs, offset, width) {
        Some(r) => println!(
            "{}: {} lines, {:.3} Hz a line ({:.2} Hz a field), sync {:.2} µs, {} harmonics, colour {:?}, sound {:?} MHz, \
             system {:?}, negative {}, console {}, carrier {:+.0} Hz",
            r.modulation, r.lines, r.line_hz, r.field_hz, r.sync_us, r.harmonics, r.colour, r.sound_mhz, r.system, r.negative,
            r.console, r.carrier_offset_hz
        ),
        None => println!("no analogue video"),
    }
}
