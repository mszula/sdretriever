//! VDL Mode 2 from a cs8 recording: every European VDL2 channel inside it (136.725, 136.775, 136.875, 136.975 MHz),
//! or the ones given:
//!   cargo run --release --example vdl2 -- capture.cs8 FC_MHz FS [CHANNEL_MHz…]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::vdl2::Listener;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let chans: Vec<f64> = if a.len() > 3 { a[3..].iter().map(|s| s.parse().unwrap()).collect() } else { vec![136.725, 136.775, 136.875, 136.975] };
    let offsets: Vec<f64> = chans.iter().map(|c| (c - fc) * 1e6).filter(|o| o.abs() < fs / 2.0 - 20e3).collect();
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, &offsets);
    // USB-sized pieces, as the radio worker gets them
    let chunk: usize = std::env::var("CHUNK").ok().and_then(|v| v.parse().ok()).unwrap_or(1 << 18);
    for c in iq.chunks(chunk) {
        l.push(c);
    }
    l.push(&vec![Complex32::default(); (fs * 0.6) as usize]);
    let s = &l.summary;
    println!("{:.1} s, channels {:?} MHz: {} bursts, {} frames ({} ms)", iq.len() as f64 / fs, chans, s.bursts, s.frames, t.elapsed().as_millis());
    for st in &s.stations {
        println!("  {} {:06X} {:?} {:?} {} frames", st.kind, st.addr, st.reg, st.flight, st.frames);
    }
    for m in &s.messages {
        let a = &m.acars;
        println!("  {:.2} s {:.3} MHz {:06X}->{:06X} mode {} reg {} label {} blk {} flight {:?} crc {} text {:?}", m.t, fc + m.channel_hz / 1e6, m.from, m.to, a.mode, a.reg, a.label, a.block_id, a.flight, a.crc_ok, a.text);
    }
}
