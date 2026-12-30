//! The HD Radio of an FM station in a cs8 recording (cu8, as an RTL-SDR gives it, when the name ends in .cu8):
//!   cargo run --release --example hdradio -- capture.cs8 FS [OFFSET_HZ]
use rustfft::num_complex::Complex32;
use sdretriever_dsp::hdradio::Listener;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs: f64 = a[1].parse().unwrap();
    let mut l = Listener::new(fs, a.get(2).map_or(0.0, |v| v.parse().unwrap()));
    let unsigned = a[0].ends_with(".cu8");
    let one = |b: u8| if unsigned { (b as f32 - 127.5) / 128.0 } else { b as i8 as f32 / 128.0 };
    let bytes = std::fs::read(&a[0]).unwrap();
    let t = std::time::Instant::now();
    let mut last = None;
    for (n, piece) in bytes.chunks((fs / 10.0) as usize * 2).enumerate() {
        l.push(&piece.chunks_exact(2).map(|c| Complex32::new(one(c[0]), one(c[1]))).collect::<Vec<_>>());
        let now = l.station();
        let said = now.clone().map(|s| (s.name, s.slogan, s.message, s.alert, s.programs));
        if said != last {
            println!("{:5.1} s {now:?}", (n + 1) as f64 / 10.0);
            last = said;
        }
    }
    println!("{:?}\nread in {} ms", l.station(), t.elapsed().as_millis());
}
