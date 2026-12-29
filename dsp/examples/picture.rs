//! The picture and the sound of analogue video in a cs8 recording: broadcast TV in AM or a camera in FM, OFFSET_HZ from
//! the centre and WIDTH_HZ wide. It writes the last picture as OUT.ppm and the sound as OUT.wav:
//!   cargo run --release --example picture -- capture.cs8 FS OFFSET_HZ WIDTH_HZ OUT [SECONDS]
use std::io::Write;

use sdretriever_dsp::picture::{Listener, WIDTH};

fn main() -> std::io::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n = |i: usize| -> f64 { a[i].parse().unwrap() };
    let (fs, offset, width) = (n(1), n(2), n(3));
    let mut data = std::fs::read(&a[0])?;
    if a.len() > 5 {
        data.truncate((n(5) * fs) as usize * 2);
    }
    let mut l = Listener::new(fs, offset, width);
    let t0 = std::time::Instant::now();
    let (mut last, mut pictures, mut sound) = (None, 0, Vec::new());
    for b in data.chunks(262_144) {
        l.push(b);
        while let Some(p) = l.pictures.pop_front() {
            pictures += 1;
            last = Some(p);
        }
        sound.append(&mut l.sound);
    }
    let took = t0.elapsed().as_secs_f64();
    let s = l.status();
    println!("{s:?}");
    println!("{pictures} pictures from {:.2} s in {:.2} s, {:.2} of the time there is", s.seconds, took, took / s.seconds);
    if let Some(p) = last {
        let mut f = std::io::BufWriter::new(std::fs::File::create(format!("{}.ppm", a[4]))?);
        write!(f, "P6\n{WIDTH} {}\n255\n", p.height)?;
        for px in p.rgba.chunks_exact(4) {
            f.write_all(&px[..3])?;
        }
    }
    let rate = l.sound_rate().round() as u32;
    let pcm: Vec<u8> = sound.iter().flat_map(|v| ((v * 32767.0) as i16).to_le_bytes()).collect();
    let mut f = std::fs::File::create(format!("{}.wav", a[4]))?;
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + pcm.len() as u32).to_le_bytes())?;
    f.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0")?;
    f.write_all(&rate.to_le_bytes())?;
    f.write_all(&(2 * rate).to_le_bytes())?;
    f.write_all(b"\x02\0\x10\0data")?;
    f.write_all(&(pcm.len() as u32).to_le_bytes())?;
    f.write_all(&pcm)
}
