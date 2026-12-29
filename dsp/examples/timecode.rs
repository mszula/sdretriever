//! Time signals from a cs8 recording of long waves: DCF77, MSF, JJY, WWVB, ALS162, e-CzasPL and the stations of EFR, listened to at once:
//!   cargo run --release --example timecode -- capture.cs8 FC_MHz FS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::timecode::Listener;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, fc);
    // a quarter of a second at a time, as the radio worker gets it, and every reading as it comes
    for c in iq.chunks((fs / 4.0) as usize) {
        if l.push(c) > 0 {
            for s in l.summary.stations.iter().filter(|s| s.at_s > l.seconds() - 61.5) {
                println!("{:7.2} s {s:?}", l.seconds());
            }
        }
    }
    println!("{:.1} s in {} ms", l.seconds(), t.elapsed().as_millis());
    for b in &l.summary.beats {
        let seconds: String = b.seconds.iter().map(|s| if *s == 255 { '?' } else { (b'0' + s) as char }).collect();
        println!("{} on {} kHz: {} {seconds}, {} missed", b.id, b.hz / 1e3, if b.marked { "since the mark" } else { "no mark yet" }, b.missed);
    }
}
