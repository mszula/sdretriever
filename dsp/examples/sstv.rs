//! SSTV pictures in a cs8 recording, on every channel for them that it has, and on MHZ in FM; each is written to
//! sstv-<n>.ppm:
//!   cargo run --release --example sstv -- capture.cs8 FC_MHz FS [MHZ]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::sstv::Listener;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mhz = |s: &String| s.parse::<f64>().unwrap() * 1e6;
    let fs: f64 = a[2].parse().unwrap();
    let mut l = Listener::new(fs, mhz(&a[1]), a.get(3).map(mhz));
    let t = std::time::Instant::now();
    let mut written = 0;
    let bytes = std::fs::read(&a[0]).unwrap();
    // and some silence, for one that the recording ends in
    for piece in bytes.chunks((fs / 2.0) as usize * 2).map(cs8_to_complex).chain((0..20).map(|_| vec![Default::default(); (fs / 2.0) as usize])) {
        l.push(&piece);
        for p in l.summary.pictures.iter().filter(|p| p.over && p.id > written).cloned().collect::<Vec<_>>() {
            written = p.id;
            println!("{:7.1} s {:.4} MHz {} {}x{} of {}, header {}, {:.0} dB", p.at_s, p.hz / 1e6, p.mode, p.width, p.rows, p.height, p.header, p.db);
            let rgb: Vec<u8> = l.picture(p.id).unwrap().chunks_exact(4).flat_map(|v| [v[0], v[1], v[2]]).collect();
            let mut out = format!("P6\n{} {}\n255\n", p.width, p.rows).into_bytes();
            out.extend(rgb);
            std::fs::write(format!("sstv-{}.ppm", p.id), out).unwrap();
        }
    }
    println!("{:.1} s read in {} ms", l.seconds(), t.elapsed().as_millis());
}
