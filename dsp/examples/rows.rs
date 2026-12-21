//! The detector on sweep rows dumped from the app (dev: header f64 bins, start Hz, bin Hz, rows, sweep ms; then
//! rows of f32 dB), printing what it finds between two frequencies and the per-bin statistics behind it:
//!   cargo run --release --example rows -- rows.bin LO_MHZ HI_MHZ [bins]
use sdretriever_dsp::detector::Detector;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let raw = std::fs::read(&a[0]).unwrap();
    let head: Vec<f64> = raw[..40].chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect();
    let (bins, start, bin_hz, n, sweep_ms) = (head[0] as usize, head[1], head[2], head[3] as usize, head[4]);
    let lo: f64 = a[1].parse::<f64>().unwrap() * 1e6;
    let hi: f64 = a[2].parse::<f64>().unwrap() * 1e6;
    let body: Vec<f32> = raw[40..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    println!("{n} rows of {bins} bins, {bin_hz} Hz, sweep {sweep_ms:.0} ms");
    let mut d = Detector::new(bins, start, bin_hz, n);
    // the app's history is newest first
    for r in (0..n).rev() {
        d.push(&body[r * bins..(r + 1) * bins]);
    }
    let an = d.analyze();
    let mut sig: Vec<_> = an.signals.iter().filter(|s| s.freq >= lo && s.freq <= hi).collect();
    sig.sort_by(|x, y| x.freq.total_cmp(&y.freq));
    println!("{} signals in range", sig.len());
    for s in &sig {
        println!(
            "  {:9.3} MHz  {:6.2}–{:6.2}  w {:5.2} MHz  peak {:4.1} mean {:4.1} act {:.2} {:?} bursts {}",
            s.freq / 1e6,
            s.freq_lo / 1e6,
            s.freq_hi / 1e6,
            (s.freq_hi - s.freq_lo) / 1e6,
            s.peak_db,
            s.mean_db,
            s.activity,
            s.kind,
            s.bursts
        );
    }
    if a.get(3).map(String::as_str) == Some("bins") {
        let i0 = ((lo - start) / bin_hz) as usize;
        let i1 = ((hi - start) / bin_hz) as usize;
        for i in i0..i1.min(bins) {
            let col: Vec<f32> = (0..n).map(|r| body[r * bins + i]).collect();
            let above = col.iter().filter(|&&x| x - an.floor[i] > 8.0).count();
            println!(
                "{:9.3} mean-floor {:5.1} max-floor {:5.1} above8 {:2}  {}",
                (start + (i as f64 + 0.5) * bin_hz) / 1e6,
                an.mean[i] - an.floor[i],
                an.max[i] - an.floor[i],
                above,
                col.iter().map(|&x| if x - an.floor[i] > 20.0 { '#' } else if x - an.floor[i] > 8.0 { '+' } else { '.' }).collect::<String>()
            );
        }
    }
}
