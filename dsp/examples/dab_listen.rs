//! One station of a DAB ensemble to a file: the AUs of a DAB+ station as LOAS (ffmpeg/ffplay play it), the
//! frames of an MP2 station as .mp2. From a cs8 capture at 2.048 MS/s centred on the ensemble:
//!   cargo run --release --example dab_listen -- capture.cs8 SID out
//! with the pictures the station sent as out-1.jpg and so on,
//! or from the demo ensemble playing the demo clips (seconds of it):
//!   cargo run --release --example dab_listen -- --demo 10 3211 out
use sdretriever_dsp::dab::{FS, demo_ensemble};
use sdretriever_dsp::dab_audio::{DemoStream, Receiver};
use sdretriever_dsp::filter::cs8_to_complex;

/// One AU as a LOAS frame carrying `asc` (StreamMuxConfig in every frame).
fn loas(au: &[u8], asc: &[u8]) -> Vec<u8> {
    let mut bits: Vec<u8> = Vec::new();
    let mut put = |v: u32, k: u32| (0..k).rev().for_each(|i| bits.push((v >> i & 1) as u8));
    put(0, 1); // useSameStreamMux
    put(0, 1); // audioMuxVersion
    put(1, 1); // allStreamsSameTimeFraming
    put(0, 6 + 4 + 3); // numSubFrames, numProgram, numLayer
    for &b in asc {
        put(b as u32, 8);
    }
    put(0, 3); // frameLengthType
    put(0xFF, 8); // latmBufferFullness
    put(0, 2); // otherDataPresent, crcCheckPresent
    let mut n = au.len();
    while n >= 255 {
        put(255, 8);
        n -= 255;
    }
    put(n as u32, 8);
    for &b in au {
        put(b as u32, 8);
    }
    while bits.len() % 8 != 0 {
        bits.push(0);
    }
    let body: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0u8, |v, &b| v << 1 | b)).collect();
    let mut out = vec![0x56, 0xE0 | (body.len() >> 8) as u8, body.len() as u8];
    out.extend(body);
    out
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (cs8, sid, out) = if a[0] == "--demo" {
        let secs: f64 = a[1].parse().unwrap();
        let aac = std::fs::read("tests/data/dab-aac.bin").unwrap();
        let mp2 = std::fs::read("tests/data/dab-mp2.bin").unwrap();
        let t = std::time::Instant::now();
        let mut d = DemoStream::new(&demo_ensemble(), 0.0, 2_700.0, &aac, &mp2, &[], 1);
        let x = d.next((secs * FS) as usize);
        println!("synthesised {secs} s in {} ms", t.elapsed().as_millis());
        (x, a[2].clone(), a[3].clone())
    } else {
        (std::fs::read(&a[0]).unwrap(), a[1].clone(), a[2].clone())
    };
    let iq = cs8_to_complex(&cs8);
    let mut rx = Receiver::new(FS, 0.0);
    rx.select(Some(&sid));
    let t = std::time::Instant::now();
    let mut frames = Vec::new();
    for c in iq.chunks(262_144) {
        rx.push(c);
        frames.extend(rx.take_frames());
    }
    for (i, s) in rx.take_slides().iter().enumerate() {
        let path = format!("{out}-{}.{}", i + 1, if s.mime == "image/png" { "png" } else { "jpg" });
        println!("picture {:?}, {:?}, {} bytes to {path}", s.name, s.trigger, s.image.len());
        std::fs::write(path, &s.image).unwrap();
    }
    let st = rx.status();
    println!("received {:.1} s in {} ms", iq.len() as f64 / FS, t.elapsed().as_millis());
    println!("{:?} {:?}, FIC {:.0} %, offset {:+.0} Hz, {} frames", st.ensemble_id, st.ensemble, st.fic_quality * 100.0, st.freq_offset_hz, st.frames);
    println!("codec {:?}\naudio {:?}, label {:?}", st.codec, st.audio, st.label);
    let Some(c) = st.codec else { return };
    let bytes: Vec<u8> = if c.kind == "aac" {
        frames.iter().filter(|f| !f.is_empty()).flat_map(|f| loas(f, &c.description)).collect()
    } else {
        frames.concat()
    };
    let path = format!("{out}.{}", if c.kind == "aac" { "loas" } else { "mp2" });
    std::fs::write(&path, bytes).unwrap();
    println!("{} frames to {path}", frames.len());
}
