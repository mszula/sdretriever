//! LoRa packets in a cs8 recording, with what they carry (LoRaWAN, Meshtastic, MeshCore, LoRa APRS, FANET):
//!   cargo run --release --example lora -- capture.cs8 FC_MHz FS [FROM_MHz TO_MHz]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::lora::scan;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let edge = |i: usize, side: f64| a.get(i).map_or(side * 0.45 * fs, |v| (v.parse::<f64>().unwrap() - fc) * 1e6);
    let t = std::time::Instant::now();
    for p in scan(&cs8_to_complex(&std::fs::read(&a[0]).unwrap()), fs, edge(3, -1.0), edge(4, 1.0)) {
        println!("{:8.3} s  {:.4} MHz  SF{} {} kHz  sync {:02x?}  {:.1} dB  CRC {:?}", p.at_s, fc + p.offset_hz / 1e6, p.sf, p.bw_hz / 1e3, p.sync_word, p.snr_db, p.crc_ok);
        if let Some(w) = &p.lorawan {
            println!("          {w:?}");
        }
        if let Some(m) = &p.mesh {
            println!("          {m:?}");
        }
        if let Some(c) = &p.core {
            println!("          {c:?}");
        }
        if let Some(a) = &p.aprs {
            println!("          {a:?}");
        }
        if let Some(f) = &p.fanet {
            println!("          {f:?}");
        }
    }
    println!("{} ms", t.elapsed().as_millis());
}
