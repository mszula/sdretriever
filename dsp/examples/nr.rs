//! 5G NR cells in a cs8 capture: synchronisation block, MIB and SIB1:
//!   cargo run --release --example nr -- capture.cs8 FC_MHz [FS]
use rustfft::num_complex::Complex32;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::nr::cells;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fc: f64 = a[1].parse().unwrap();
    let fs: f64 = a.get(2).map_or(20e6, |v| v.parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let t = std::time::Instant::now();
    let found = cells(&iq, fs, fc * 1e6, -fs / 2.0, fs / 2.0);
    println!("{} cells ({} ms)", found.len(), t.elapsed().as_millis());
    for c in found {
        println!(
            "PCI {:4}  block at {:.2} MHz (GSCN {}, {} kHz, {}), {:.0} dB, {} blocks, frequency error {:.0} Hz",
            c.pci,
            c.freq_hz / 1e6,
            c.gscn,
            c.scs_khz,
            c.bands.join("/"),
            c.snr_db,
            c.blocks,
            c.cfo_hz
        );
        println!("     {:?}\n     {:?}{}", c.mib, c.sib1, if c.cut_off { " (cut off by the capture's edge)" } else { "" });
    }
}
