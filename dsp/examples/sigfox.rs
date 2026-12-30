//! Sigfox messages in a recording: cargo run --release --example sigfox -- <file.cs8> <sample rate> <centre, Hz>

use sdretriever_dsp::sigfox::scan_cs8;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, path, fs, center] = args.as_slice() else {
        eprintln!("sigfox <file.cs8> <sample rate> <centre, Hz>");
        std::process::exit(2);
    };
    let (fs, center): (f64, f64) = (fs.parse().expect("sample rate"), center.parse().expect("centre"));
    let cs8 = std::fs::read(path).expect("recording");
    let from = std::time::Instant::now();
    // the way the monitor goes: 6 s at a time, 2 of them again in the next piece
    let bytes = |s: f64| (s * fs) as usize * 2;
    let mut at = 0;
    while at == 0 || at + bytes(2.0) < cs8.len() {
        let piece = &cs8[at..(at + bytes(6.0)).min(cs8.len())];
        for m in scan_cs8(piece, fs, center).iter().flat_map(|r| &r.messages) {
            let said = m.bit.map_or_else(|| format!("{:02x?}", m.payload), |b| format!("one bit: {}", b as u8));
            println!(
                "{:8.2} s  {:.4} MHz  {:.0} Bd  {:5.1} dB  {:X}  message {}  {said}  transmissions {:?}{}",
                at as f64 / 2.0 / fs + m.first_s,
                m.freq_hz / 1e6,
                m.baud,
                m.snr_db,
                m.id,
                m.seq,
                m.copies,
                if m.wants_reply { "  waits for a reply" } else { "" }
            );
        }
        at += bytes(4.0);
    }
    eprintln!("{:.1} s of signal in {:.2} s", cs8.len() as f64 / 2.0 / fs, from.elapsed().as_secs_f64());
}
