//! DRM (Digital Radio Mondiale) in a cs8 recording, its reference frequency near OFFSET_HZ from the centre, or
//! anywhere in the recording with `scan`:
//!   cargo run --release --example drm -- capture.cs8 FS OFFSET_HZ
//!   cargo run --release --example drm -- capture.cs8 FS scan
use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use sdretriever_dsp::drm::report;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs: f64 = a[1].parse().unwrap();
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let offsets = if a[2] == "scan" { candidates(&iq, fs) } else { vec![a[2].parse().unwrap()] };
    for off in offsets {
        match report(&iq, fs, off) {
            Some(r) => {
                let mer = r.constellation.as_ref().map_or(f32::NAN, |c| c.mer_db);
                println!("{:+.0} Hz: mode {:?}, {} Hz, MSC {}, SDC {}, FAC {}/{}, SDC {}/{}, MER {mer:.1} dB", r.reference_offset_hz,
                    r.mode, r.bandwidth_hz, r.msc, r.sdc, r.fac_ok, r.fac_total, r.sdc_ok, r.sdc_total);
                for s in &r.services {
                    println!("  {s:?}");
                }
            }
            None => println!("{off:+.0} Hz: no DRM"),
        }
    }
}

/// Places where three tones stand out 750, 2250 and 3000 Hz apart, as DRM's frequency references do, plus 5 kHz:
/// the middle of a channel that reaches 5 kHz either side of its reference.
fn candidates(iq: &[Complex32], fs: f64) -> Vec<f64> {
    let n = 1 << 20;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let mut psd = vec![0f32; n];
    let mut buf = vec![Complex32::default(); n];
    for at in (0..iq.len().saturating_sub(n)).step_by(n / 2) {
        for (i, b) in buf.iter_mut().enumerate() {
            let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos();
            *b = iq[at + i] * w;
        }
        fft.process(&mut buf);
        for (k, v) in buf.iter().enumerate() {
            psd[(k + n / 2) % n] += v.norm_sqr();
        }
    }
    let df = fs / n as f64;
    let mut sum = vec![0f64; n + 1];
    for (i, &p) in psd.iter().enumerate() {
        sum[i + 1] = sum[i] + p as f64;
    }
    let w = (150.0 / df) as usize;
    let around = |i: usize| ((sum[i + w] - sum[i - w]) / (2 * w) as f64) as f32;
    let tone = |f: f64| (f / df).round() as usize;
    let (o1, o2, o3) = (tone(750.0), tone(2250.0), tone(3000.0));
    let mut out: Vec<f64> = Vec::new();
    for b in w + 1..n - o3 - w - 2 {
        let peak = |i: usize| psd[i - 1].max(psd[i]).max(psd[i + 1]);
        let s = [o1, o2, o3].iter().map(|&o| peak(b + o) / around(b + o)).fold(f32::MAX, f32::min);
        let f = (b as f64 - (n / 2) as f64) * df;
        if s > 4.0 && out.last().is_none_or(|&l| f - l > 2_000.0) {
            out.push(f);
        }
    }
    out.into_iter().map(|f| f + 5_000.0).collect()
}
