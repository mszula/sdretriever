//! Radioteletype in a cs8 capture, as it is heard with the dial at an offset from the middle:
//!   cargo run --release --example rtty -- FILE.cs8 RATE_MSPS OFFSET_HZ [usb|lsb|cw]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::receiver::{Mode, Receiver, Squelch};
use sdretriever_dsp::rtty::Decoder;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cs8 = std::fs::read(&a[0]).unwrap();
    let fs = a[1].parse::<f64>().unwrap() * 1e6;
    let mode = a.get(3).map_or(Mode::Usb, |m| Mode::parse(m).unwrap());
    let mut rx = Receiver::new(fs, a[2].parse().unwrap(), mode, if mode == Mode::Cw { 500.0 } else { 2_700.0 }, Squelch::Off);
    let mut decoder = Decoder::new(rx.audio_rate);
    let second = 2 * fs as usize;
    println!("{:.1} s", cs8.len() as f64 / second as f64);
    cs8.chunks(second).for_each(|x| decoder.push(&rx.process(&cs8_to_complex(x))));
    decoder.end();
    while let Some(t) = decoder.take() {
        println!("{} Bd, {} Hz apart around {:.0} Hz, {} lost:\n{}\n", t.baud, t.shift_hz, t.middle_hz, t.lost, t.text);
    }
}
