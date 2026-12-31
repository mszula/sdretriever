//! The data before a warning on NOAA Weather Radio or a broadcast station (SAME) from a cs8 capture:
//!   cargo run --release --example same -- FILE.cs8 RATE_MSPS OFFSET_HZ [wfm]
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::fm::{FmDemod, StereoAudio};
use sdretriever_dsp::receiver::{Mode, Receiver, Squelch};
use sdretriever_dsp::same::Decoder;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let fs = a[1].parse::<f64>().unwrap() * 1e6;
    let offset: f64 = a[2].parse().unwrap();
    let (rate, sound) = if a.get(3).is_some_and(|m| m == "wfm") {
        let mut demod = FmDemod::new(fs, offset);
        let mut audio = StereoAudio::new(demod.fs1, 75.0);
        let (mut disc, mut mpx, mut out) = (Vec::new(), Vec::new(), Vec::new());
        demod.process(&iq, &mut disc, &mut mpx);
        audio.process(&disc, &mut out);
        (audio.fs, out.chunks(2).map(|c| (c[0] + c[1]) / 2.0).collect())
    } else {
        let mut rx = Receiver::new(fs, offset, Mode::Nfm, 16_000.0, Squelch::Off);
        (rx.audio_rate, rx.process(&iq))
    };
    println!("{:.1} s of sound at {rate:.0} Hz", sound.len() as f64 / rate);
    for alert in Decoder::new(rate).push(&sound) {
        println!("{alert:?}");
    }
}
