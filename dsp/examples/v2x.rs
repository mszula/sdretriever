//! Vehicles and roadside units on 5.9 GHz (802.11p) in a cs8 recording at 10 or 20 MS/s, the ITS channel at
//! `CHANNEL_MHz`: station types, messages and warnings, never positions or identities:
//!   cargo run --release --example v2x -- capture.cs8 FC_MHz FS CHANNEL_MHz
//! or the demo's street, `OFFSET_kHz` off the channel, at 10 MS/s:
//!   cargo run --release --example v2x -- --synth out.cs8 SECONDS [OFFSET_kHz]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::v2x::report;
use sdretriever_dsp::wasm::synth_v2x;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let p = |i: usize| a[i].parse::<f64>().unwrap();
    if a[0] == "--synth" {
        let offset = a.get(3).map_or(0.0, |x| x.parse::<f64>().unwrap() * 1e3);
        std::fs::write(&a[1], synth_v2x(offset, p(2), 1)).unwrap();
        return;
    }
    let (fc, fs, ch) = (p(1), p(2), p(3));
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match report(&iq, fs, fc * 1e6, (ch - fc) * 1e6) {
        Some(r) => {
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
        None => println!("no 802.11p packets"),
    }
}
