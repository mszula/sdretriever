//! DVB-T's TPS, ISDB-T's TMCC, ATSC 1.0's field syncs, ATSC 3.0's bootstrap and DTMB's frame headers in a cs8 capture at a TV channel's
//! elementary rate (8/7 of its width: 64/7 MS/s for 8 MHz, 8 for 7, 48/7 for 6), centred on the channel:
//!   cargo run --release --example tv -- capture.cs8 [6|7|8] [MHz of the channel, for ATSC 3.0's clock]
//! With `--synth dvbt|isdbt|dtmb|atsc|atsc3` instead of a file it makes the signal itself (with noise, a frequency error and a
//! drifting clock), to time the decoders. The data of ATSC, DVB-T and DTMB is decoded down to the services, DVB-T's BITS=n
//! bits out of Viterbi at most (4 million unless set).
use rustfft::num_complex::Complex32;
use sdretriever_dsp::filter::{cs8_to_complex, resample_poly};
use sdretriever_dsp::{atsc, atsc3, dtmb, dvbt, isdbt};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (mut iq, fs) = if a[0] == "--synth" {
        match a[1].as_str() {
            "dvbt" => {
                let p = dvbt::synth::Params { mode: 1, constellation: 2, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 3, cell_id: Some(0x0E21) };
                let fs = 64e6 / 7.0;
                (dvbt::synth::received(&dvbt::synth::signal(&p, 8.0, 0.5, 1), fs, 3_100.0, 9.0, 0.05, 1), fs)
            }
            "isdbt" => {
                let p = isdbt::synth::Params { mode: 3, den: 8, partial: true, emergency: false, layers: vec![(1, 1, 3, 1), (3, 2, 2, 12)] };
                let (x, own) = isdbt::synth::signal(&p, 0.5, 1);
                (resample_poly(&dvbt::synth::received(&x, own, 1_900.0, 9.0, 0.05, 1), 27, 32), 48e6 / 7.0)
            }
            "dtmb" => {
                let fs = 64e6 / 7.0;
                (dvbt::synth::received(&dtmb::synth::signal(945, 0.5, 1), fs, 2_700.0, 9.0, 0.05, 1), fs)
            }
            "atsc3" => (atsc3::synth::DEMO.received(48e6 / 7.0, 563e6, 300.0, 9.0, 0.05, 0.5, 0.05, 1), 48e6 / 7.0),
            _ => (atsc::synth::signal(48e6 / 7.0, 0.5, 2_500.0, 0.05, 1), 48e6 / 7.0),
        }
    } else {
        let mhz: f64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(8.0);
        (cs8_to_complex(&std::fs::read(&a[0]).unwrap()), mhz * 8e6 / 7.0)
    };
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    // the symbol length the features measured, as the app passes it
    let width = (fs * 7.0 / 8.0) * 0.95;
    let tu = sdretriever_dsp::features::analyze(&iq, fs, 0.0, width).ofdm.map(|o| o.tu_us);
    println!("OFDM symbol from the features: {tu:?} µs");
    let t = std::time::Instant::now();
    let bits = std::env::var("BITS").ok().and_then(|v| v.parse().ok()).unwrap_or(4_000_000);
    match dvbt::report_with_data(&iq, fs, tu, bits) {
        Some(mut r) => {
            let data = r.data.take();
            println!("DVB-T {r:?}");
            match data {
                Some(d) => {
                    println!("  {} symbols, {} packets, {} uncorrectable", d.symbols, d.packets, d.bad_packets);
                    println!("  network {:?}", d.ts.network_name);
                    for s in &d.ts.services {
                        println!("  {:#06x} {:?} {:?} {:?} {:?}", s.id, s.name, s.provider, s.streams, s.now);
                    }
                }
                None => println!("  data not decoded"),
            }
        }
        None => println!("no TPS"),
    }
    println!("  {} ms", t.elapsed().as_millis());
    let t = std::time::Instant::now();
    match isdbt::report(&iq, fs, tu) {
        Some(r) => println!("ISDB-T {r:?}"),
        None => println!("no TMCC"),
    }
    println!("  {} ms", t.elapsed().as_millis());
    let t = std::time::Instant::now();
    match atsc3::report(&iq, fs, a.get(2).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) * 1e6) {
        Some(mut r) => {
            let mer = r.cells.take().map(|c| c.mer_db);
            println!("ATSC 3.0 {r:?}, MER of L1-Basic {mer:?} dB");
        }
        None => println!("no bootstrap"),
    }
    println!("  {} ms", t.elapsed().as_millis());
    let t = std::time::Instant::now();
    match atsc::report_with_data(&iq, fs) {
        Some(mut r) => {
            let data = r.data.take();
            println!("ATSC {} fields, quality {:.3}, pilot {:.1} dB, {:+.0} Hz off", r.fields, r.sync_quality, r.pilot_db, r.pilot_offset_hz);
            match data {
                Some(d) => {
                    println!("  {} fields, MER {:.1} dB, {} packets, {} uncorrectable", d.fields, d.mer_db, d.packets, d.bad_packets);
                    for s in &d.ts.services {
                        println!("  {:#06x} {:?}.{:?} {:?} {:?}", s.id, s.lcn, s.minor, s.name, s.streams);
                    }
                }
                None => println!("  data not decoded"),
            }
        }
        None => println!("no ATSC field syncs"),
    }
    println!("  {} ms", t.elapsed().as_millis());
    let t = std::time::Instant::now();
    match dtmb::report_with_data(&iq, fs, usize::MAX) {
        Some(r) => {
            println!("DTMB header {}, {} frames, quality {:.3}", r.header, r.frames, r.sync_quality);
            match r.data {
                Some(d) => {
                    println!("  {} {} {} carriers, interleaver {}, {:.2} Mbit/s", d.constellation, d.code_rate, d.carriers, d.interleaver, d.bitrate_mbps);
                    println!("  MER {:.1} dB, {} packets, {} uncorrectable", d.mer_db, d.packets, d.bad_packets);
                    println!("  network {:?}", d.ts.network_name);
                    for s in &d.ts.services {
                        println!("  {:#06x} {:?} {:?} {:?}", s.id, s.name, s.provider, s.streams);
                    }
                }
                None => println!("  data not decoded"),
            }
        }
        None => println!("no DTMB frame headers"),
    }
    println!("  {} ms", t.elapsed().as_millis());
}
