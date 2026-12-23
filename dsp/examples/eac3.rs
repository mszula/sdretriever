//! Decodes an AC-3 or E-AC-3 elementary stream (sync frames back to back, as `.ac3` and `.ec3` files hold them) to a
//! stereo WAV of 32-bit floats, and says how many frames it decoded and dropped.
//!
//!     cargo run --release --example eac3 -- in.ec3 [out.wav] [dither seed]

use sdretriever_dsp::eac3::{Decoder, info};
use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&args[1]).expect("input");
    let mut dec = Decoder::seeded(args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1));
    let (mut pcm, mut rate) = (Vec::<f32>::new(), 48_000);
    let (mut good, mut dropped, mut other, mut skipped) = (0, 0, 0, 0usize);
    let mut at = 0;
    while at + 8 <= data.len() {
        let Some(i) = info(&data[at..]) else {
            at += 1;
            skipped += 1;
            continue;
        };
        if at + i.len > data.len() { break; }
        if !i.primary() {
            other += 1;
        } else if let Some(p) = dec.decode(&data[at..at + i.len]) {
            good += 1;
            rate = p.rate;
            pcm.extend_from_slice(&p.samples);
        } else {
            dropped += 1;
        }
        at += i.len;
    }
    let peak = pcm.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    println!("{good} frames decoded, {dropped} dropped, {other} of other substreams, {skipped} bytes skipped");
    println!("{} Hz, {:.2} s, peak {:.3}", rate, pcm.len() as f64 / 2.0 / rate as f64, peak);
    if let Some(path) = args.get(2) {
        let mut f = std::fs::File::create(path).expect("output");
        let bytes = (pcm.len() * 4) as u32;
        let mut h = Vec::new();
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + bytes).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * 8).to_le_bytes());
        h.extend_from_slice(&8u16.to_le_bytes());
        h.extend_from_slice(&32u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&bytes.to_le_bytes());
        f.write_all(&h).expect("write");
        for v in &pcm { f.write_all(&v.to_le_bytes()).expect("write"); }
    }
}
