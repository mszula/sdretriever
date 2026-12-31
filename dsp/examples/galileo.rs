//! Galileo's satellites in a cs8 recording of 1575.42 MHz, followed and read, and whether they are the real ones (OSNMA). It
//! takes two minutes or more, and at least 1.8 MHz around the frequency:
//!   cargo run --release --example galileo -- capture.cs8 FC_MHz FS [UNIX_TIME_AT_START]
//! or a synthetic stretch with a made-up operator's messages, which are read with that one's keys, or how well it does with
//! weak satellites and how long it takes:
//!   cargo run --release --example galileo -- --synth out.cs8 FS SECONDS
//!   cargo run --release --example galileo -- --made-up capture.cs8 FC_MHz FS
//!   cargo run --release --example galileo -- --weak
//!   cargo run --release --example galileo -- --speed
use rustfft::num_complex::Complex32;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::galileo::{Listener, OnAir, RATE_HZ, Transmitter};
use sdretriever_dsp::osnma::{Operator, Trust};
use std::time::Instant;

const PRNS: [u8; 8] = [2, 5, 9, 14, 19, 25, 30, 34];
/// A Tuesday of week 1400.
const GST: u32 = 1400 * 604_800 + 2 * 86_400 + 5 * 3600;

fn operator() -> Operator {
    Operator::new("example", &PRNS, GST)
}

/// Satellites that move towards and away, heard by a radio that is off by a few ppm.
fn sky(count: usize, cn0_db: impl Fn(usize) -> f64) -> Vec<OnAir> {
    let sat = |i: usize| OnAir { prn: PRNS[i], cn0_db: cn0_db(i), offset_hz: 2_100.0 - 640.0 * i as f64, drift_hz_s: 0.4 - 0.17 * i as f64, delay_s: 0.073 + 0.0021 * i as f64 };
    (0..count).map(sat).collect()
}

/// Seconds of work for a second of the stream, and for the hardest block of it.
fn hear(l: &mut Listener, fs: f64, seconds: f64, mut next: impl FnMut(usize) -> Vec<Complex32>) -> (f64, f64) {
    let (block, mut spent, mut most) = (65_536, 0.0, 0f64);
    for _ in 0..(seconds * fs / block as f64) as usize {
        let x = next(block);
        let t = Instant::now();
        l.push(&x, None);
        let took = t.elapsed().as_secs_f64();
        (spent, most) = (spent + took, most.max(took));
    }
    (spent / seconds, most)
}

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--speed" {
        println!("satellites: the work for each second, over 10 s at a time, and the longest for 32 ms");
        for count in [0, 4, 8] {
            let mut tx = Transmitter::new(operator(), &sky(count, |_| 44.0), GST, RATE_HZ, 1, 1);
            let mut l = Listener::new(RATE_HZ, operator().trust());
            let work: Vec<(f64, f64)> = (0..6).map(|_| hear(&mut l, RATE_HZ, 10.0, |n| tx.next(n))).collect();
            println!("{count}, {} followed: {:.3?} s, {:.3} s", l.report().satellites.len(), work.iter().map(|w| w.0).collect::<Vec<_>>(), work.iter().fold(0f64, |m, w| m.max(w.1)));
        }
        return;
    }
    if a[0] == "--weak" {
        println!("dB-Hz: pages read of the 84 that four satellites each sent, how strong they seemed, the verdict");
        let level = |cn0: u32| {
            let mut tx = Transmitter::new(operator(), &sky(4, |_| cn0 as f64), GST, RATE_HZ, 2, cn0 as u64);
            let mut l = Listener::new(RATE_HZ, operator().trust());
            hear(&mut l, RATE_HZ, 170.0, |n| tx.next(n));
            let r = l.report();
            let read: Vec<(u32, f32)> = r.satellites.iter().map(|s| (s.pages, s.cn0_db)).collect();
            println!("{cn0}: {read:.1?}, {:?}", r.verdict);
        };
        for some in (30..=42).step_by(2).collect::<Vec<u32>>().chunks(4) {
            std::thread::scope(|s| some.iter().for_each(|&cn0| drop(s.spawn(move || level(cn0)))));
        }
        return;
    }
    if a[0] == "--synth" {
        let (fs, seconds) = (a[2].parse::<f64>().unwrap(), a[3].parse::<f64>().unwrap());
        let mut tx = Transmitter::new(operator(), &sky(6, |i| 46.0 - 1.5 * i as f64), GST, fs, 1, 1);
        let mut out = Vec::new();
        for _ in 0..(seconds * fs / 65_536.0) as usize {
            out.extend(tx.next(65_536).iter().flat_map(|v| [v.re, v.im]).map(|v| (v * 24.0).round().clamp(-127.0, 127.0) as i8 as u8));
        }
        std::fs::write(&a[1], out).unwrap();
        return;
    }
    let trust = if a[0] == "--made-up" {
        a.remove(0);
        operator().trust()
    } else {
        Trust::galileo()
    };
    let (fc, fs) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse::<f64>().unwrap());
    let start: Option<f64> = a.get(3).map(|t| t.parse().unwrap());
    let bytes = std::fs::read(&a[0]).unwrap();
    let mut l = Listener::new(fs, trust);
    let step = (fc - 1575.42e6) / fs;
    let (mut n, mut said) = (0usize, 0);
    for b in bytes.chunks(131_072) {
        let mut x = cs8_to_complex(b);
        for v in &mut x {
            *v *= Complex32::from_polar(1.0, (std::f64::consts::TAU * (step * n as f64).fract()) as f32);
            n += 1;
        }
        l.push(&x, start.map(|t| t + n as f64 / fs));
        if l.seconds() as usize / 10 > said {
            said = l.seconds() as usize / 10;
            println!("{:?}", l.report());
        }
    }
    println!("{:#?}", l.report());
}
