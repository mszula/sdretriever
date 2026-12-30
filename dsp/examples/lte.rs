//! LTE carriers and cell IDs in a cs8 capture:
//!   cargo run --release --example lte -- capture.cs8 FC_MHz [FS]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::lte::{MIN_PSS, cells, earfcn, pss_strength, to_lte_rate};
use rustfft::num_complex::Complex32;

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
    // the 100 kHz raster over the first 0.2 s, then the best centres at least 1.4 MHz apart
    let mut scan = Vec::new();
    let mut d = -fs / 2.0 + 1e6;
    while d <= fs / 2.0 - 1e6 + 1.0 {
        scan.push((pss_strength(&iq, fs, d, 0.2), fc + d / 1e6));
        d += 100e3;
    }
    scan.sort_by(|x, y| y.0.total_cmp(&x.0));
    let mut chosen: Vec<f64> = Vec::new();
    for (s, f) in scan {
        if s < MIN_PSS {
            break;
        }
        if chosen.iter().all(|g| (f - g).abs() >= 1.4) {
            chosen.push(f);
        }
    }
    chosen.sort_by(f64::total_cmp);
    println!("carriers with PSS over {:.1} dB: {chosen:.1?} ({} ms)", 10.0 * MIN_PSS.log10(), t.elapsed().as_millis());
    for f in chosen {
        let y = to_lte_rate(&iq, fs, (f - fc) * 1e6);
        let band = (earfcn(f * 1e6, false), earfcn(f * 1e6, true));
        println!("== {f:.1} MHz {band:?}");
        let mut cs = cells(&y);
        cs.sort_by(|x, y| y.above_db.total_cmp(&x.above_db));
        for c in cs {
            let duplex = if c.tdd { "TDD" } else { "FDD" };
            println!("   PCI {:3}  (N1 {}, N2 {})  {:4.1} dB over the floor, SSS {}/{} {duplex}", c.pci, c.n1, c.n2, c.above_db, c.sss_votes, c.sss_total);
        }
    }
}
