//! Writes a synthetic FM capture with RDS stations as cs8:
//!   cargo run --release --example rds_synth -- out.cs8 [fs] [seconds] [noise]
//! Stations sit at -600, +300 and +700 kHz from the centre.
use sdretriever_dsp::rds_synth::{SynthStation, synth_cs8};

fn main() {
    let mut a = std::env::args().skip(1);
    let out = a.next().expect("output file");
    let fs: f64 = a.next().map_or(2.28e6, |v| v.parse().unwrap());
    let secs: f64 = a.next().map_or(3.0, |v| v.parse().unwrap());
    let noise: f32 = a.next().map_or(0.05, |v| v.parse().unwrap());
    let mut b = SynthStation::example(300e3);
    b.pi = 0x3402;
    b.ps = "DRUGA FM".into();
    b.rt = "Now playing: The Test Signals - On the air".into();
    b.level = 0.25;
    let mut c = SynthStation::example(700e3);
    c.pi = 0x3C03;
    c.ps = "TRZECIA ".into();
    c.rt = "A weaker station".into();
    c.level = 0.08;
    let stations = [SynthStation::example(-600e3), b, c];
    std::fs::write(&out, synth_cs8(fs, secs, &stations, noise, 11)).unwrap();
    for s in &stations {
        eprintln!("{:+} kHz: PI {:04X} {:?} {:?}", s.offset_hz / 1e3, s.pi, s.ps, s.rt);
    }
}
