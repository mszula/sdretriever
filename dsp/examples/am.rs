//! AM channels in a cs8 recording: is it speech, and is the carrier keyed or steady:
//!   cargo run --release --example am -- capture.cs8 FC_MHz FS CHANNEL_MHz...
//! or every busy channel of one, on the 8.33 kHz raster:
//!   cargo run --release --example am -- --scan capture.cs8 FC_MHz FS
//! or a synthetic keyed voice channel:
//!   cargo run --release --example am -- --synth out.cs8 FC_MHz FS CHANNEL_MHz SECONDS
use sdretriever_dsp::am::{analyse, synth_capture};
use sdretriever_dsp::filter::cs8_to_complex;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let (fc, fs, f, secs): (f64, f64, f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap());
        std::fs::write(&a[1], synth_capture(fs, (f - fc) * 1e6, secs, 2.0, 1.5, 3.0, 5)).unwrap();
        return;
    }
    let scan = a[0] == "--scan";
    let a = if scan { &a[1..] } else { &a[..] };
    let (fc, fs): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    let channels: Vec<f64> = if scan { busy(&iq, fs, fc) } else { a[3..].iter().map(|v| v.parse::<f64>().unwrap()).collect() };
    for f in channels {
        match analyse(&iq, fs, (f - fc) * 1e6) {
            Some(r) => println!(
                "{f:.4} MHz: {}, carrier up {:.0}% of the time, modulation {:.0}%, rhythm {:.2}, carrier line {:.2}",
                if r.speech { "speech" } else { "no speech" },
                r.carrier_share * 100.0,
                r.modulation * 100.0,
                r.rhythm,
                r.carrier_line
            ),
            None => println!("{f:.4} MHz: too short"),
        }
    }
}

/// Channels of the 25/3 kHz raster more than 15 dB over the median, in MHz, away from the edges and from zero.
fn busy(iq: &[Complex32], fs: f64, fc: f64) -> Vec<f64> {
    let n = 1 << 14;
    let fft = rustfft::FftPlanner::new().plan_fft_forward(n);
    let mut p = vec![0f32; n];
    for c in iq.chunks_exact(n).take(64) {
        let mut b = c.to_vec();
        fft.process(&mut b);
        p.iter_mut().zip(&b).for_each(|(s, v)| *s += v.norm_sqr());
    }
    let step = 25e3 / 3.0;
    let lo = ((fc * 1e6 - fs * 0.45) / step).ceil() as i64;
    let hi = ((fc * 1e6 + fs * 0.45) / step).floor() as i64;
    let power = |hz: f64| {
        let k0 = ((hz - fc * 1e6) / fs * n as f64).round() as i64;
        let w = (3e3 / fs * n as f64).ceil() as i64;
        (k0 - w..=k0 + w).map(|k| p[k.rem_euclid(n as i64) as usize]).sum::<f32>()
    };
    let all: Vec<(f64, f32)> = (lo..=hi).map(|k| k as f64 * step).filter(|hz| (hz - fc * 1e6).abs() > 20e3).map(|hz| (hz, power(hz))).collect();
    let mut sorted: Vec<f32> = all.iter().map(|x| x.1).collect();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[sorted.len() / 2];
    all.iter().filter(|x| x.1 > 31.6 * floor).map(|x| x.0 / 1e6).collect()
}
