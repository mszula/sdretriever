//! The HD Radio of an FM station in a cs8 recording (cu8, as an RTL-SDR gives it, when the name ends in .cu8), and the
//! sound of one of its programmes as an .aac file, when asked for:
//!   cargo run --release --example hdradio -- capture.cs8 FS [OFFSET_HZ [PROGRAM OUT.aac]]
//! `synth` in place of the recording takes a made-up station instead.
use rustfft::num_complex::Complex32;
use sdretriever_dsp::hdradio::{self, Listener};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs: f64 = a[1].parse().unwrap();
    let offset_hz = a.get(2).map_or(0.0, |v| v.parse().unwrap());
    let mut l = Listener::new(fs, offset_hz);
    let program = a.get(3).map(|v| v.parse().unwrap());
    l.select(program);
    let iq: Vec<Complex32> = if a[0] == "synth" {
        let mut x = vec![Complex32::default(); (4.0 * hdradio::synth::LOOP_S * fs) as usize];
        hdradio::synth::add_demo(&mut x, fs, offset_hz);
        x
    } else {
        let unsigned = a[0].ends_with(".cu8");
        let one = |b: u8| if unsigned { (b as f32 - 127.5) / 128.0 } else { b as i8 as f32 / 128.0 };
        std::fs::read(&a[0]).unwrap().chunks_exact(2).map(|c| Complex32::new(one(c[0]), one(c[1]))).collect()
    };
    let t = std::time::Instant::now();
    let (mut last, mut sound) = (None, Vec::new());
    for (n, piece) in iq.chunks((fs / 10.0) as usize).enumerate() {
        l.push(piece);
        for frame in l.take_frames() {
            // a header of ADTS: AAC-LC at 22.05 kHz, and SBR shows by itself
            let (len, channels) = (frame.len() + 7, l.codec().map_or(2, |c| c.channels));
            sound.extend([0xFF, 0xF1, 0x5C | (channels >> 2) as u8, (channels << 6) as u8 | (len >> 11) as u8]);
            sound.extend([(len >> 3) as u8, (len << 5) as u8 | 0x1F, 0xFC]);
            sound.extend(&frame);
        }
        let now = l.station();
        let said = now.clone().map(|s| (s.name, s.slogan, s.message, s.alert, s.programs));
        if said != last {
            println!("{:5.1} s {now:?}", (n + 1) as f64 / 10.0);
            last = said;
        }
    }
    println!("{:?}\nread in {} ms", l.station(), t.elapsed().as_millis());
    if let (Some(n), Some(out)) = (program, a.get(4)) {
        let (ok, lost) = l.sound_stats();
        println!("HD{n}: {ok} packets, {lost} lost");
        std::fs::write(out, sound).unwrap();
    }
}
