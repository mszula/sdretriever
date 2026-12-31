//! DVB-S and DVB-S2 in a cs8 capture: the system, the symbol rate, the modulation and the programmes.
//!   cargo run --release --example dvbs -- capture.cs8 20 [MHz from the middle] [MHz wide]
//! The second number is the sample rate in MS/s. Without a width the carrier may take up to four fifths of the capture.
//! With `--synth dvbs|dvbs2 MBd [dB]` instead of a file it makes the signal itself, at the same rate, to time the decoder;
//! with `--synth noise` it shows what a signal costs that is neither.
use sdretriever_dsp::dvbs::synth::{Air, Live, Source};
use sdretriever_dsp::dvbs::{Iq, report};
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::mpeg_ts::synth::Mux;

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let number = |v: Option<&String>| v.and_then(|s| s.parse::<f64>().ok());
    let synth = (a[0] == "--synth").then(|| {
        let system = a.remove(1);
        let rate = if system == "noise" { 1e6 } else { 1e6 * a.remove(1).parse::<f64>().expect("MBd") };
        let snr_db = if a.len() > 2 { a.remove(1).parse().expect("dB") } else { 12.0 };
        (system, rate, snr_db)
    });
    let fs = 1e6 * number(a.get(1)).expect("the sample rate, MS/s");
    let (iq, width) = match synth {
        Some((system, symbol_rate, snr_db)) => {
            let mux = Mux::example_dvbt();
            let source = if system == "dvbs2" { Source::dvbs2(mux, &[(13, false, true)], 0) } else { Source::dvbs(mux, 2) };
            let snr_db = if system == "noise" { -40.0 } else { snr_db };
            let air = Air { fs, symbol_rate, roll_off: 0.35, offset_hz: 21_000.0, drift_hz_s: 200.0, ppm: 9.0, snr_db, wander: 5.0, inverted: false };
            (Live::new(source, air, 1).next((0.5 * fs) as usize), 1.35 * symbol_rate)
        }
        None => (cs8_to_complex(&std::fs::read(&a[0]).expect("a capture")), 0.8 * fs),
    };
    let offset_hz = 1e6 * number(a.get(2)).unwrap_or(0.0);
    let width_hz = number(a.get(3)).map_or(width, |w| 1e6 * w);
    let read = |at: usize, out: &mut [_]| out.copy_from_slice(&iq[at..at + out.len()]);
    let t = std::time::Instant::now();
    let r = report(&Iq { len: iq.len(), fs, read: &read }, offset_hz, width_hz, usize::MAX);
    println!("{} ms for {:.2} s of signal", t.elapsed().as_millis(), iq.len() as f64 / fs);
    let Some(r) = r else { return println!("no DVB-S or DVB-S2") };
    println!("{} {} {}, {:.1} kBd, roll-off {:?}, {:.1} kHz from the middle", r.system, r.modulation, r.code_rate, r.symbol_rate / 1e3, r.roll_off, r.offset_hz / 1e3);
    println!("MER {:.1} dB, {} good, {} bad, short frames {}, pilots {}, upside down {}", r.mer_db, r.good, r.bad, r.short_frames, r.pilots, r.inverted);
    match r.ts {
        Some(ts) => {
            println!("network {:?}", ts.network_name);
            ts.services.iter().for_each(|s| println!("  {:#06x} {:?} {:?} {:?} {:?}", s.id, s.name, s.provider, s.streams, s.now));
        }
        None => println!("no transport stream{}", if r.generic { ": other data" } else { "" }),
    }
}
