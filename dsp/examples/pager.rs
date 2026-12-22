//! POCSAG and FLEX pagers on a cs8 recording. One channel:
//!   cargo run --release --example pager -- capture.cs8 FC_MHz FS CHANNEL_MHz
//! or every busy 12.5 kHz channel of a wide recording (power over the floor first, then the decoders):
//!   cargo run --release --example pager -- --scan capture.cs8 FC_MHz FS
//! Only what the network is comes out: never the addresses, and the messages are not read.
use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::pager::{Summary, report};

fn line(s: &Summary) -> String {
    let mut out = format!("{} at {:?}", s.protocols.join(" and "), s.rates);
    if let Some(l) = s.levels {
        out += &format!(" ({l} levels)");
    }
    out += &format!(", {} batches or frames, {} words, {} pages to {} receivers", s.batches, s.words, s.pages, s.receivers);
    out += &format!(" (tone {}, numeric {}, text {}, other {})", s.tone, s.numeric, s.alpha, s.other);
    if let (Some(c), Some(f)) = (s.cycle, s.frame) {
        out += &format!(", cycle {c} frame {f}");
    }
    out
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--scan" {
        let (fc, fs): (f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap());
        let iq = cs8_to_complex(&std::fs::read(&a[1]).unwrap());
        let n = (fs / 6250.0).round() as usize;
        let fft = FftPlanner::new().plan_fft_forward(n);
        let mut acc = vec![0f32; n];
        for s in 0..(iq.len() / n).min(400) {
            let mut b: Vec<Complex32> = iq[s * n..(s + 1) * n].to_vec();
            fft.process(&mut b);
            for (x, v) in acc.iter_mut().zip(&b) {
                *x += v.norm_sqr();
            }
        }
        let mut sorted = acc.clone();
        sorted.sort_by(f32::total_cmp);
        let floor = sorted[n / 2];
        let bin = |k: usize| if k < n / 2 { k as f64 } else { k as f64 - n as f64 } * fs / n as f64;
        let mut peaks: Vec<usize> = (0..n)
            .filter(|&k| bin(k).abs() < 0.42 * fs && bin(k).abs() > 30e3)
            .filter(|&k| acc[k] > 10.0 * floor && acc[k] >= acc[(k + 1) % n] && acc[k] >= acc[(k + n - 1) % n])
            .collect();
        peaks.sort_by(|&x, &y| acc[y].total_cmp(&acc[x]));
        peaks.truncate(40);
        println!("{} busy channels over 10 dB", peaks.len());
        for k in peaks {
            let off = bin(k);
            let db = 10.0 * (acc[k] / floor).log10();
            match report(&iq, fs, off) {
                Some(s) => println!("{:.4} MHz +{db:.0} dB: {}", fc + off / 1e6, line(&s)),
                None => println!("{:.4} MHz +{db:.0} dB: no pager", fc + off / 1e6),
            }
        }
        return;
    }
    let (fc, fs, f): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match report(&iq, fs, (f - fc) * 1e6) {
        Some(s) => println!("{}", line(&s)),
        None => println!("no pager"),
    }
}
