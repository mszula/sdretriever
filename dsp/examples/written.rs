//! What is written in the sound of a cs8 capture (radioteletype, Morse and more), as it is heard with the dial at an offset
//! from the middle:
//!   cargo run --release --example written -- FILE.cs8 RATE_MSPS OFFSET_HZ [usb|lsb|cw|am|nfm]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::receiver::{Mode, Receiver, Squelch};
use sdretriever_dsp::written::Writer;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cs8 = std::fs::read(&a[0]).unwrap();
    let fs = a[1].parse::<f64>().unwrap() * 1e6;
    let mode = a.get(3).map_or(Mode::Usb, |m| Mode::parse(m).unwrap());
    let wide = match mode {
        Mode::Cw => 500.0,
        Mode::Am => 8_000.0,
        Mode::Nfm => 12_500.0,
        _ => 2_700.0,
    };
    let mut rx = Receiver::new(fs, a[2].parse().unwrap(), mode, wide, Squelch::Off);
    let mut writer = Writer::new(rx.audio_rate);
    let second = 2 * fs as usize;
    println!("{:.1} s", cs8.len() as f64 / second as f64);
    let t = std::time::Instant::now();
    cs8.chunks(second / 10 * 2).for_each(|x| writer.push(&rx.process(&cs8_to_complex(x))));
    writer.end();
    for t in writer.take(false) {
        println!("{}: {:.1} Bd, {} Hz apart, {:.0} Hz, {} lost:\n{}\n", t.kind, t.baud, t.shift_hz, t.middle_hz, t.lost, t.text);
    }
    println!("in {:.1} s", t.elapsed().as_secs_f64());
}
