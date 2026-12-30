//! Radio amateurs in FT8, FT4, JS8 and WSPR in a cs8 recording, on every frequency they use for each that the recording has:
//!   cargo run --release --example hams -- capture.cs8 FC_MHz FS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::{ft8, ft8_message, js8, wspr, wspr_message};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let head = |mode: &str, dial: f64, n: usize, t: std::time::Instant| {
        println!("{mode} on {:.4} MHz: {n} in {:.1} s, {} ms", dial / 1e6, iq.len() as f64 / fs, t.elapsed().as_millis());
    };
    let mut calls = ft8_message::Calls::default();
    for mut c in [&ft8::FT8, &ft8::FT4].into_iter().chain(&js8::JS8).flat_map(|m| ft8::Channel::all(m, fs, fc)) {
        let t = std::time::Instant::now();
        let mut out = Vec::new();
        iq.chunks((fs / 4.0) as usize).for_each(|p| c.push(p, usize::MAX, &mut calls, &mut out));
        c.finish(&mut calls, &mut out);
        head(&c.mode.name.to_uppercase(), c.dial_hz, out.len(), t);
        let mut talks = js8::Talks::default();
        for d in &mut out {
            talks.follow(d);
            println!("{:7.2} s {:+5.0} dB {:6.1} Hz  {}", d.at_s, d.db, d.audio_hz, d.message.text);
        }
    }
    let mut calls = wspr_message::Calls::default();
    for dial in wspr::DIALS_HZ.into_iter().filter(|&d| wspr::Channel::fits(fs, fc, d)) {
        let t = std::time::Instant::now();
        let (mut c, mut out) = (wspr::Channel::new(fs, fc, dial), Vec::new());
        iq.chunks((fs / 4.0) as usize).for_each(|p| c.push(p, usize::MAX, &mut calls, &mut out));
        c.finish(&mut calls, &mut out);
        head("WSPR", dial, out.len(), t);
        for d in &out {
            let r = &d.report;
            let (call, locator) = (r.call.as_deref().unwrap_or("<...>"), r.locator.as_deref().unwrap_or(""));
            println!("{:7.2} s {:+5.0} dB {:6.1} Hz, drift {:+.1} Hz  {call} {locator} {} dBm", d.at_s, d.db, d.audio_hz, d.drift_hz, r.power);
        }
    }
}
