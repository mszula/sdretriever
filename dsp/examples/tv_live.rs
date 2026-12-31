//! Plays a recording of a TV channel the way the app does it live, and writes the multiplex's transport stream:
//!   cargo run --release --example tv_live -- dvbt|atsc|dtmb capture.cs8 [6|7|8] > out.ts
//!   cargo run --release --example tv_live -- dvbs:SYMBOL_RATE capture.cs8 MS/s > out.ts
//! The capture is at 8/7 of the channel's width (of DVB-S and DVB-S2, at the rate given), centred on it. How fast each stretch went is on the error output.

use std::io::{Read, Write};

use sdretriever_dsp::tv_live::{Joined, Slicer, StretchDecoder, System};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let system = System::parse(&a[0]).expect("dvbt, atsc, dtmb or dvbs:RATE");
    let mhz: f64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(if system == System::Atsc { 6.0 } else { 8.0 });
    let fs = if a[0].starts_with("dvbs") { mhz * 1e6 } else { mhz * 8e6 / 7.0 };
    let mut file = std::io::BufReader::new(std::fs::File::open(&a[1]).expect("a capture"));
    let mut slicer = Slicer::new(system, fs);
    let mut decoder = StretchDecoder::new(system, fs);
    let mut joined = Joined::new(system);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let mut chunk = vec![0u8; 1 << 20];
    let (mut busy, mut n) = (0f64, 0);
    while file.read_exact(&mut chunk).is_ok() {
        slicer.push(&chunk);
        while let Some((cut, at)) = slicer.take() {
            let t = std::time::Instant::now();
            let s = decoder.decode(&cut);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            (busy, n) = (busy + ms, n + 1);
            let Some(s) = s else {
                eprintln!("{:.1} s: nothing, {ms:.0} ms", at as f64 / fs);
                continue;
            };
            let bad = s.packets.iter().filter(|p| p.1.is_none()).count();
            eprintln!("{:.1} s: MER {:.1} dB, {} packets, {bad} bad, {ms:.0} ms", at as f64 / fs, s.mer_db, s.packets.len());
            for p in joined.push(at, &s) {
                out.write_all(p).expect("written");
            }
        }
    }
    let every = slicer.step() as f64 / fs * 1e3;
    eprintln!("{} packets, {} bad, {} errors; {:.0} ms of work for {every:.0} ms of signal", joined.good, joined.bad, joined.demux.summary().errors, busy / n.max(1) as f64);
}
