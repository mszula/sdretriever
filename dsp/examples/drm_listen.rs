//! Listens to a DRM station in a recording: plays its services as the app does and counts the audio frames that came
//! through. With a third name it writes the frames of the first service that has sound.
//!
//!     cargo run --release --example drm_listen -- FILE.cs8 FS OFFSET_HZ [OUT]
//!
//! OUT holds the AudioSpecificConfig and then the frames, each after its length (u16, big-endian; 0 for one that was lost).

use sdretriever_dsp::drm_live::Receiver;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(file), Some(fs), Some(at)) = (args.get(1), args.get(2), args.get(3)) else {
        return eprintln!("drm_listen FILE.cs8 FS OFFSET_HZ [OUT]");
    };
    let (fs, at): (f64, f64) = (fs.parse().expect("FS"), at.parse().expect("OFFSET_HZ"));
    let data = std::fs::read(file).expect("the recording");
    let mut rx = Receiver::new(fs, at);
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut text = None;
    let step = 2 * (0.1 * fs) as usize;
    for (n, piece) in data.chunks(step).enumerate() {
        rx.push(&cs8_to_complex(piece));
        let s = rx.status();
        if s.service.is_none()
            && let Some(first) = s.services.iter().find(|s| s.audio)
        {
            rx.select(Some(first.id));
        }
        if s.text != text {
            println!("{:6.1} s  text: {:?}", n as f64 * 0.1, s.text);
            text = s.text;
        }
        if n % 50 == 49 {
            println!(
                "{:6.1} s  FAC {:3.0} %  MER {:4.1} dB  {:+.2} Hz  frames {} good, {} lost",
                (n + 1) as f64 * 0.1, 100.0 * s.fac_quality, s.mer_db.unwrap_or(0.0), s.freq_offset_hz, s.audio.ok, s.audio.lost
            );
        }
        frames.extend(rx.take_frames());
    }
    let s = rx.status();
    println!("{:?} {:?} Hz {:?} long interleaving {:?}", s.mode, s.bandwidth_hz, s.msc, s.long_interleaving);
    for v in &s.services {
        println!("  {v:?}");
    }
    println!("{:?}", s.codec);
    let heard = frames.iter().filter(|f| !f.is_empty()).count();
    println!("frames: {} good, {} lost; {heard} of {} play", s.audio.ok, s.audio.lost, frames.len());
    if let (Some(out), Some(codec)) = (args.get(4), &s.codec) {
        let mut b = (codec.description.len() as u16).to_be_bytes().to_vec();
        b.extend(&codec.description);
        for f in &frames {
            b.extend((f.len() as u16).to_be_bytes());
            b.extend(f);
        }
        std::fs::write(out, b).expect("OUT");
    }
}
