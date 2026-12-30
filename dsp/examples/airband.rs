//! The whole airband at once in a cs8 recording: who spoke where, and what the speaker plays:
//!   cargo run --release --example airband -- capture.cs8 FC_MHz FS [out.wav]
//! FS is 20 MS/s, or a half, a quarter and so on of it.
use sdretriever_dsp::airband::{AUDIO_RATE, Airband};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let iq = std::fs::read(&a[0]).unwrap();
    let mut rx = Airband::new(fs, fc * 1e6, 118e6, 137e6);
    let mut audio = Vec::new();
    let mut playing = None;
    for (i, piece) in iq.chunks((fs * 0.1) as usize * 2).enumerate() {
        audio.extend(rx.push(piece));
        let t = (i + 1) as f64 * 0.1;
        if rx.playing() != playing {
            playing = rx.playing();
            println!("{t:6.1} s: {}", playing.map_or("silence".into(), |hz| format!("playing {:.4} MHz", hz / 1e6)));
        }
        for h in rx.take_heard() {
            println!("{t:6.1} s: {:.4} MHz spoke for {:.1} s, {:.0} dB over the noise{}", h.hz / 1e6, h.seconds, h.db, if h.steady { ", and goes on" } else { "" });
        }
    }
    if let Some(out) = a.get(3) {
        std::fs::write(out, wav(&audio)).unwrap();
    }
}

/// A WAV file of 16-bit samples.
fn wav(audio: &[f32]) -> Vec<u8> {
    let (rate, bytes) = (AUDIO_RATE.round() as u32, 2 * audio.len() as u32);
    let mut w = Vec::from(*b"RIFF");
    w.extend((36 + bytes).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(rate.to_le_bytes());
    w.extend((2 * rate).to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend(bytes.to_le_bytes());
    w.extend(audio.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
    w
}
