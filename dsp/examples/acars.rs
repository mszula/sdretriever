//! VHF ACARS from a cs8 recording of the airband: every 25 kHz channel inside it, listened to at once:
//!   cargo run --release --example acars -- capture.cs8 FC_MHz FS
//! FS a multiple of 25 kHz.
use rustfft::num_complex::Complex32;
use sdretriever_dsp::acars::Listener;
use sdretriever_dsp::filter::cs8_to_complex;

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
    l.push(&vec![Complex32::default(); (fs * 0.1) as usize]);
    let s = &l.summary;
    println!("{:.1} s: {} messages, {} aircraft ({} ms)", iq.len() as f64 / fs, s.count, s.aircraft.len(), t.elapsed().as_millis());
    for m in &s.messages {
        let a = &m.acars;
        println!("  {:.2} s {:.3} MHz {} {} label {} blk {} flight {:?} text {:?}", m.t, m.channel_hz / 1e6, if m.down { "from" } else { "to" }, a.reg, a.label, a.block_id, a.flight, a.text);
    }
}
