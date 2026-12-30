//! Analogue FM voice on a cs8 recording: speech, and the CTCSS tone or DCS code under it. One channel:
//!   cargo run --release --example nfm -- capture.cs8 FC_MHz FS CHANNEL_MHz
//! or every busy 6.25 kHz channel of a wide recording (power over the floor first, then the analysis):
//!   cargo run --release --example nfm -- --scan capture.cs8 FC_MHz FS
//! Nothing of what is said is kept: only whether it is speech.
use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::nfm::{Report, report};

fn line(r: &Report) -> String {
    let squelch = match (r.ctcss_hz, r.dcs) {
        (Some(t), _) => format!("CTCSS {t} Hz"),
        (_, Some(d)) => format!("DCS {:03}{}", d.code, if d.inverted { " inverted" } else { "" }),
        _ => "no squelch code".into(),
    };
    let call = r.selcall.as_ref().map_or(String::new(), |c| format!(", selective call {} ({:.0} ms a tone)", c.system, c.tone_ms));
    format!(
        "{squelch}{call}, speech {} (rhythm {:.2}), deviation {:.1} kHz, carrier up {:.0}% of {:.1} s",
        r.speech,
        r.rhythm,
        r.deviation_khz,
        100.0 * r.carrier_share,
        r.seconds
    )
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--scan" {
        let (fc, fs): (f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap());
        let iq = cs8_to_complex(&std::fs::read(&a[1]).unwrap());
        let n = (fs / 6250.0).round() as usize;
        let fft = FftPlanner::new().plan_fft_forward(n);
        let mut acc = vec![0f32; n];
        let blocks = iq.len() / n;
        for s in (0..blocks).step_by((blocks / 400).max(1)) {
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
        peaks.truncate(30);
        println!("{} busy channels over 10 dB", peaks.len());
        for k in peaks {
            let off = bin(k);
            let db = 10.0 * (acc[k] / floor).log10();
            match report(&iq, fs, off) {
                Some(r) => println!("{:.4} MHz +{db:.0} dB: {}", fc + off / 1e6, line(&r)),
                None => println!("{:.4} MHz +{db:.0} dB: not analogue FM", fc + off / 1e6),
            }
        }
        return;
    }
    let (fc, fs, f): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    match report(&iq, fs, (f - fc) * 1e6) {
        Some(r) => println!("{}", line(&r)),
        None => println!("not analogue FM"),
    }
}
