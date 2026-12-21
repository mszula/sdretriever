//! NB-IoT cells in a cs8 capture:
//!   cargo run --release --example nbiot -- capture.cs8 FC_MHz FS [LO_kHz HI_kHz]
//! The range (from the centre) is the whole capture by default. QUIET=1 prints only what was read, not its content.
use rustfft::num_complex::Complex32;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::nbiot::read;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fc: f64 = a[1].parse::<f64>().unwrap() * 1e6;
    let fs: f64 = a[2].parse().unwrap();
    let edge = |i: usize, all: f64| a.get(i).map_or(all, |v| v.parse::<f64>().unwrap() * 1e3);
    let (lo, hi) = (edge(3, -fs / 2.0), edge(4, fs / 2.0));
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    // LIMIT_MS / SKIP_MS: use only a slice of the capture
    let ms = |k: &str| std::env::var(k).ok().map(|v| (v.parse::<f64>().unwrap() * fs / 1e3) as usize);
    if let Some(skip) = ms("SKIP_MS") {
        iq.drain(..skip.min(iq.len()));
    }
    if let Some(n) = ms("LIMIT_MS") {
        iq.truncate(n);
    }
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let t = std::time::Instant::now();
    let found = read(&iq, fs, fc, lo, hi);
    let took = t.elapsed().as_millis();
    let quiet = std::env::var("QUIET").is_ok();
    for r in &found {
        let c = &r.cell;
        println!(
            "{:.4} MHz  SNR {:.1} dB  NPSS {:.0}x  NSSS {:.2} over {} frames  {}  MIB {} ({} of {} blocks alone)  \
             SIB1 {} ({} of {} repetitions alone, {} PLMNs)",
            c.freq_hz / 1e6,
            c.snr_db,
            r.npss_over,
            r.nsss_match,
            r.nsss_frames,
            c.mode.unwrap_or("?"),
            if c.mib { "read" } else { "-" },
            r.mib_alone,
            r.mib_blocks,
            if r.sib1 { "read" } else { "-" },
            r.sib1_alone,
            r.sib1_reps,
            c.plmns.len()
        );
        if !quiet {
            println!("  {c:?}");
        }
    }
    println!("{} cells, {} ms for {:.2} s of signal", found.len(), took, iq.len() as f64 / fs);
}
