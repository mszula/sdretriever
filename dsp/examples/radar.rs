//! A pulse radar in a cs8 recording: what its pulses repeat, their width and the turn of its antenna, the kind
//! judged at the frequency given:
//!   cargo run --release --example radar -- capture.cs8 FS FREQ_MHz
//! or a synthetic one (KIND: surveillance, marine, weather, ssr), `OFFSET_kHz` off the centre, with noise and drift:
//!   cargo run --release --example radar -- --synth out.cs8 KIND FS SECONDS [OFFSET_kHz]
use sdretriever_dsp::radar::{Detector, Stream, demo, report};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let p = |i: usize| a[i].parse::<f64>().unwrap();
    if a[0] == "--synth" {
        let (fs, seconds) = (p(3), p(4));
        let offset = a.get(5).map_or(0.0, |x| x.parse::<f64>().unwrap() * 1e3);
        let mut s = Stream::new(&demo(&a[2], 1), fs, offset, seconds, 4.0, 15.0, 1);
        let mut out = Vec::with_capacity((fs * seconds) as usize * 2);
        let mut left = (fs * seconds) as usize;
        while left > 0 {
            let k = left.min(1 << 18);
            out.extend(s.cs8(k));
            left -= k;
        }
        std::fs::write(&a[1], out).unwrap();
        return;
    }
    let (fs, mhz) = (p(1), p(2));
    let mut d = Detector::new(fs);
    for piece in std::fs::read(&a[0]).unwrap().chunks(1 << 19) {
        d.push_cs8(piece);
    }
    let c = d.finish();
    println!("{} pulses in {:.1} s{}", c.pulses.len(), c.seconds, if c.overflow { " (too many: not a radar)" } else { "" });
    match report(&c, mhz * 1e6) {
        Some(r) => {
            let turn = match (r.rotation_s, r.slower_than_s) {
                (Some(s), _) => format!("turns every {s:.2} s"),
                (None, Some(s)) => format!("turns slower than every {s:.0} s"),
                _ if r.steady => "steady".to_string(),
                _ => "no turn".to_string(),
            };
            let pri = if r.jittered { "jittered".to_string() } else { format!("{:?} µs", r.pri_us) };
            println!("{}: {:.1} pulses/s ({pri}), {:.2} µs wide, {turn}, {} passes, peak {:.0} dB", r.kind, r.prf_hz, r.width_us, r.passes, r.peak_db);
            if !r.modes.is_empty() {
                println!("secondary radar modes {}", r.modes.join(", "));
            }
        }
        None => println!("no radar"),
    }
}
