//! BLE advertising packets in a cs8 capture:
//!   cargo run --release --example ble -- capture.cs8 FC_MHz FS [CHANNEL_MHz]
use sdretriever_dsp::ble::{decode, devices};
use sdretriever_dsp::filter::cs8_to_complex;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fc: f64 = a[1].parse().unwrap();
    let fs: f64 = a[2].parse().unwrap();
    let ch: f64 = a.get(3).map_or(2402.0, |v| v.parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let t = std::time::Instant::now();
    let packets = decode(&iq, fs, (ch - fc) * 1e6);
    let secs = iq.len() as f64 / fs;
    println!("good CRC {} ({:.0}/s), {} ms", packets.len(), packets.len() as f64 / secs, t.elapsed().as_millis());
    let mut chans = std::collections::BTreeMap::<u8, usize>::new();
    for p in &packets {
        *chans.entry(p.channel).or_default() += 1;
    }
    println!("whitening channels: {chans:?}");
    let ds = devices(&packets);
    println!("devices {}, radios ≈ {}", ds.len(), ds.iter().map(|d| d.radio + 1).max().unwrap_or(0));
    for d in ds {
        let types: Vec<String> = d.pdu_types.iter().map(|(t, n)| format!("{t}×{n}")).collect();
        println!(
            "{} {:6} {:3} pkt  types {:20} {:6.1} dB  Δf {:+3.0} kHz  radio {}  {:18} apple {:02X?} find_my {:?} nearby {:?} ip {:?} cdp {:?} names {:?} tx {:?}",
            d.address,
            d.address_kind,
            d.packets,
            types.join(","),
            d.level_db,
            d.freq_offset_hz / 1e3,
            d.radio,
            d.category,
            d.apple,
            d.find_my,
            d.nearby_state,
            d.airplay_ip,
            d.ms_cdp,
            d.names,
            d.tx_power
        );
        if let Some(s) = &d.sensor {
            println!("    {s:?}");
        }
    }
}
