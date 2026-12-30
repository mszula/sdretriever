//! A channel of a TETRAPOL network in a cs8 recording:
//!   cargo run --release --example tetrapol -- capture.cs8 FC_MHz FS CHANNEL_MHz
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::tetrapol::report;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs, channel): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match report(&iq, fs, (channel - fc) * 1e6) {
        Some(r) => {
            println!("coded as in {}: {} frames of data and {} of speech out of {} in {:.1} s, {:+.0} Hz off", if r.uhf { "UHF" } else { "VHF" }, r.data, r.speech, r.frames, r.seconds, r.freq_offset_hz - (channel - fc) * 1e6);
            println!("{:?}", r.system);
        }
        None => println!("no TETRAPOL"),
    }
}
