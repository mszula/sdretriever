//! UMTS (3G) cells in a cs8 capture: scrambling codes, and the network, areas and cell from the broadcast channel:
//!   cargo run --release --example umts -- capture.cs8 FC_MHz [FS]
use rustfft::num_complex::Complex32;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::umts::cells;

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
    let found = cells(&iq, fs, fc * 1e6, -fs / 2.0, fs / 2.0, &[]);
    println!("{} carriers ({} ms)", found.len(), t.elapsed().as_millis());
    for c in found {
        println!(
            "{:.1} MHz (band {}), code {} at {:.1} dB, others {:?}, frequency error {:.0} Hz ({:+.2} ppm)",
            c.freq_hz / 1e6,
            c.bands.join("/"),
            c.code,
            c.ec_io_db,
            c.others,
            c.cfo_hz,
            c.cfo_hz as f64 / c.freq_hz * 1e6
        );
        println!("     {:?} LAC {:?} RAC {:?} cell {:?} (RNC {:?}), SFN {:?}, {} blocks", c.plmn, c.lac, c.rac, c.cell_id, c.rnc, c.sfn, c.blocks);
    }
}
