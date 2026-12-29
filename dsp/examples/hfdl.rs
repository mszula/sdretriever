//! HFDL from a cs8 recording of short waves: every channel inside the aircraft's bands, listened to at once:
//!   cargo run --release --example hfdl -- capture.cs8 FC_MHz FS
use rustfft::num_complex::Complex32;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::hfdl::Listener;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, fc);
    // USB-sized pieces, as the radio worker gets them
    for c in iq.chunks(1 << 18) {
        l.push(c);
    }
    l.push(&vec![Complex32::default(); (0.3 * fs) as usize]);
    let s = &l.summary;
    println!("{:.1} s: {} bursts read, {} lost ({} ms)", l.seconds(), s.bursts, s.lost, t.elapsed().as_millis());
    for (t, hz, rate, long, p) in &s.log {
        print!("  {t:.2} s {:.0} kHz {rate} bit/s {}: ", hz / 1e3, if *long { "4.2 s" } else { "1.8 s" });
        match p {
            Some(p) => println!("{p:?}"),
            None => println!("lost"),
        }
    }
    println!("{:?}", s.constellation().map(|c| (c.modulation, c.mer_db)));
}
