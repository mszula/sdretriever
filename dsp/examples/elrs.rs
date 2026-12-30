//! ExpressLRS links in a recording: cargo run --release --example elrs -- <file.cs8> <sample rate> <centre, Hz>

use sdretriever_dsp::elrs::scan_cs8;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, path, fs, center] = args.as_slice() else {
        eprintln!("elrs <file.cs8> <sample rate> <centre, Hz>");
        std::process::exit(2);
    };
    let (fs, center): (f64, f64) = (fs.parse().expect("sample rate"), center.parse().expect("centre"));
    let cs8 = std::fs::read(path).expect("recording");
    let from = std::time::Instant::now();
    // the way the monitor goes
    let bytes = |s: f64| (s * fs) as usize * 2;
    let mut at = 0;
    while at == 0 || at + bytes(2.0) < cs8.len() {
        let piece = &cs8[at..(at + bytes(6.0)).min(cs8.len())];
        for l in scan_cs8(piece, fs, center).iter().flat_map(|r| &r.links) {
            println!(
                "{:8.2} s  version {}  {:3.0} packets/s of {} bytes  {:3} read  {:5.1} dB  answers {}  on {}",
                at as f64 / 2.0 / fs + l.first_s,
                l.version,
                l.packets_per_s,
                l.bytes,
                l.packets,
                l.snr_db,
                l.telemetry.map_or("unknown".into(), |n| if n == 0 { "never".into() } else { format!("1 in {n}") }),
                l.channels.iter().map(|f| format!("{:.3}", f / 1e6)).collect::<Vec<_>>().join(" ")
            );
        }
        at += bytes(4.0);
    }
    eprintln!("{:.1} s of signal in {:.2} s", cs8.len() as f64 / 2.0 / fs, from.elapsed().as_secs_f64());
}
