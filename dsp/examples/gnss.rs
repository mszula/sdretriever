//! Navigation satellites in a cs8 recording that covers one of their bands (they lie under the noise): GPS, Galileo,
//! BeiDou, QZSS and SBAS on 1575.42 MHz, BeiDou also on 1561.098, GLONASS on 1598–1605.4:
//!   cargo run --release --example gnss -- capture.cs8 FC_MHz FS
//! or a synthetic stretch of the demo's sky, of the band named by gps, beidou or glonass:
//!   cargo run --release --example gnss -- --synth out.cs8 FC_MHz FS BAND
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::gnss::Band;
use sdretriever_dsp::wasm::synth_gnss;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let p = |i: usize| a[i].parse::<f64>().unwrap();
    if a[0] == "--synth" {
        let (fc, fs) = (p(2), p(3));
        let band = Band::ALL.into_iter().find(|b| a.get(4).is_none_or(|n| n == b.class())).expect("gps, beidou or glonass");
        std::fs::write(&a[1], synth_gnss(band.class(), fs, band.hz() - fc * 1e6, 0.1, 0.0, 1)).unwrap();
        return;
    }
    let (fc, fs) = (p(1), p(2));
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mut looked = false;
    for band in Band::ALL {
        let Some(sky) = band.sky(&iq, fs, fc * 1e6) else { continue };
        looked = true;
        println!("{:.3} MHz: {} satellites", band.hz() / 1e6, sky.satellites.len());
        for s in &sky.satellites {
            println!("  {}{:<3} {:.1} dB-Hz, carrier {:+.0} Hz", s.system.letter(), s.prn, s.cn0_db, s.offset_hz);
        }
    }
    if !looked {
        println!("too short, or none of the satellites' bands in it");
    }
}
