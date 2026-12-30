//! Meteors in a cs8 recording, by the echoes of a carrier at HZ_MHz:
//!   cargo run --release --example trails -- capture.cs8 FC_MHz FS HZ_MHz
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::trails::Listener;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mhz = |i: usize| a[i].parse::<f64>().unwrap() * 1e6;
    let fs: f64 = a[2].parse().unwrap();
    let mut l = Listener::new(fs, mhz(1), mhz(3));
    let t = std::time::Instant::now();
    let bytes = std::fs::read(&a[0]).unwrap();
    let mut echoes = Vec::new();
    // and some silence, for an echo that the recording ends in
    for piece in bytes.chunks((fs / 2.0) as usize * 2).map(cs8_to_complex).chain(vec![vec![Default::default(); fs as usize]; 3]) {
        l.push(&piece);
        let n = l.take();
        echoes.extend(n.echoes);
        echoes.retain(|e| !n.gone.contains(&e.at_s));
    }
    for e in &echoes {
        println!("{:8.2} s for {:5.2} s, {:+7.1} Hz, {:.0} dB", e.at_s, e.for_s, e.hz - mhz(3), e.db);
    }
    println!("{} echoes, read in {} ms", echoes.len(), t.elapsed().as_millis());
}
