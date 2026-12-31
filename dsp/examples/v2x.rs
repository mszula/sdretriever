//! Vehicles and roadside units on 5.9 GHz in a cs8 recording at 10 or 20 MS/s: station types, messages, warnings and
//! where they are, never identities. 802.11p in the ITS channel at `CHANNEL_MHz`, or C-V2X wherever its channel is:
//!   cargo run --release --example v2x -- capture.cs8 FC_MHz FS [CHANNEL_MHz]
//! or the demo's street, `OFFSET_kHz` off the channel, at 10 MS/s, and its C-V2X at 20 MS/s:
//!   cargo run --release --example v2x -- --synth out.cs8 SECONDS [OFFSET_kHz]
//!   cargo run --release --example v2x -- --synth-sidelink out.cs8 SECONDS [OFFSET_kHz]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::wasm::{synth_cv2x, synth_v2x};
use sdretriever_dsp::{cv2x, v2x};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let p = |i: usize| a[i].parse::<f64>().unwrap();
    if a[0].starts_with("--synth") {
        let offset = a.get(3).map_or(0.0, |x| x.parse::<f64>().unwrap() * 1e3);
        let make = if a[0] == "--synth" { synth_v2x } else { synth_cv2x };
        std::fs::write(&a[1], make(offset, p(2), 1)).unwrap();
        return;
    }
    let (fc, fs) = (p(1), p(2));
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let r = match a.get(3) {
        Some(ch) => v2x::report(&iq, fs, fc * 1e6, (ch.parse::<f64>().unwrap() - fc) * 1e6),
        None => cv2x::report(&iq, fs, fc * 1e6),
    };
    eprintln!("{:.2} s of work", t.elapsed().as_secs_f64());
    let Some(r) = r else {
        println!("no {} packets", if a.len() > 3 { "802.11p" } else { "C-V2X" });
        return;
    };
    println!("{} channel {}: {} packets in {:.2} s", r.standard, r.channel, r.packets, r.seconds);
    for s in &r.stations {
        println!("  station type {:>2}: {} packets, {}{}", s.kind, s.packets, s.messages.join(", "), if s.signed { ", signed" } else { "" });
        if let Some(p) = &s.place {
            println!("    {p:?}");
        }
    }
    for w in &r.warnings {
        println!("  warning: cause {} sub-cause {}", w.cause, w.sub);
    }
}
