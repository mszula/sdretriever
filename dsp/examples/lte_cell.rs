//! MIB and SIB1 of the strongest cell (or a given PCI) on an LTE carrier in a cs8 capture, and the warnings to everybody
//! in one of a second or more:
//!   cargo run --release --example lte_cell -- capture.cs8 FC_MHz FS CARRIER_MHz [PCI]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::lte_cell::read;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fc: f64 = a[1].parse().unwrap();
    let fs: f64 = a[2].parse().unwrap();
    let carrier: f64 = a[3].parse().unwrap();
    let pci: Option<u16> = a.get(4).map(|v| v.parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    // LIMIT_MS / SKIP_MS: use only a slice of the capture
    let ms = |k: &str| std::env::var(k).ok().map(|v| (v.parse::<f64>().unwrap() * fs / 1e3) as usize);
    if let Some(skip) = ms("SKIP_MS") {
        iq.drain(..skip.min(iq.len()));
    }
    if let Some(n) = ms("LIMIT_MS") {
        iq.truncate(n);
    }
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let t = std::time::Instant::now();
    let info = read(&iq, fs, (carrier - fc) * 1e6, pci, None);
    println!("{info:#?}\n({} ms)", t.elapsed().as_millis());
    if info.and_then(|i| i.sib1).is_some_and(|s| s.warnings_ms.is_some()) {
        let pages = sdretriever_dsp::lte_warnings::Warnings::default().read(&std::fs::read(&a[0]).unwrap(), fs, (carrier - fc) * 1e6);
        println!("{pages:#?}");
    }
}
