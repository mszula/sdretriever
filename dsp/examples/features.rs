//! Features of a signal in a cs8 capture, as JSON:
//!   cargo run --release --example features -- capture.cs8 FS OFFSET_HZ WIDTH_HZ [SECONDS]
use sdretriever_dsp::features::analyze;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs: f64 = a[1].parse().unwrap();
    let offset: f64 = a[2].parse().unwrap();
    let width: f64 = a[3].parse().unwrap();
    let secs: f64 = a.get(4).map_or(0.25, |v| v.parse().unwrap());
    let raw = std::fs::read(&a[0]).unwrap();
    let skip = (fs * 0.01) as usize * 2; // the first samples after tuning are unsettled
    let take = ((fs * secs) as usize * 2).min(raw.len() - skip);
    let mut iq = cs8_to_complex(&raw[skip..skip + take]);
    let mean = iq.iter().sum::<rustfft::num_complex::Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let t = std::time::Instant::now();
    let f = analyze(&iq, fs, offset, width);
    let mut j = serde_json::to_value(&f).unwrap();
    j["ms"] = (t.elapsed().as_millis() as u64).into();
    println!("{j}");
}
