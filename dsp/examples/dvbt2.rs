//! DVB-T2 P1 symbols and the L1 signalling in a cs8 capture at a channel's elementary rate (64/7 MS/s for 8 MHz,
//! 8 MS/s for 7 MHz), centred on the channel (SHOW_IDS=1 prints the network, system and cell IDs):
//!   cargo run --release --example dvbt2 -- capture.cs8 [7]
//! BLOCKS=n also decodes the PLPs, n FEC blocks at most, and lists the services of the transport stream.
use sdretriever_dsp::dvbt2::{FS_7MHZ, FS_8MHZ, report_with_data};
use sdretriever_dsp::filter::cs8_to_complex;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs = if a.get(1).map(String::as_str) == Some("7") { FS_7MHZ } else { FS_8MHZ };
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let t = std::time::Instant::now();
    let blocks = std::env::var("BLOCKS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let Some(r) = report_with_data(&iq, fs, 0.0, blocks) else {
        println!("no P1 ({} ms)", t.elapsed().as_millis());
        return;
    };
    println!("{:?} FFT {:?} guards {:?} mixed {} frame {:?} ms, {} ms", r.preamble, r.fft, r.guards, r.mixed, r.frame_ms, t.elapsed().as_millis());
    for p in &r.p1 {
        println!("  P1 at {:9.1} µs  S1 {:03b} S2 {:04b}  quality {:.2}  offset {:+.0} Hz", p.at_us, p.s1, p.s2, p.quality, p.freq_offset_hz);
    }
    let Some(l1) = &r.l1 else {
        println!("L1 did not decode");
        return;
    };
    // the identities stay out of the output unless asked for: recordings come from real places
    let ids = std::env::var("SHOW_IDS").is_ok();
    let id = |v: u16| if ids { format!("{v:#06x}") } else { "****".into() };
    println!(
        "L1: {:?}, guard {}, {}{}, frame {:.3} ms ({} data symbols, {} frames a super-frame), L1-post {}, v{:?}, MER {:.1} dB",
        l1.streams, l1.guard, l1.pilots, if l1.extended { " extended" } else { "" }, l1.frame_ms, l1.data_symbols, l1.frames,
        l1.l1_modulation, l1.version, l1.mer_db
    );
    println!("  network {} T2 system {} cell {}", id(l1.network_id), id(l1.t2_system_id), id(l1.cell_id));
    if !l1.post {
        println!("  L1-post did not decode");
    }
    for f in &l1.frequencies_hz {
        println!("  RF {:.3} MHz", f / 1e6);
    }
    for p in &l1.plps {
        println!(
            "  PLP {} type {} {:?} {:?} {:?}{} {:?} blocks {} every {} frame(s){} -> {:.2} Mbit/s",
            p.id, p.kind, p.payload, p.modulation, p.code_rate, if p.rotated { " rotated" } else { "" }, p.fec, p.blocks,
            p.frame_interval, if p.hem { " HEM" } else { "" }, p.bitrate_mbps.unwrap_or(0.0)
        );
    }
    let Some(d) = &r.data else {
        if blocks > 0 {
            println!("no data symbols decoded");
        }
        return;
    };
    println!("data: {} frames, {} ms", d.frames, t.elapsed().as_millis());
    for p in &d.plps {
        println!("  PLP {}: {}/{} FEC blocks, {} packets, {} with a bad CRC-8", p.id, p.good, p.blocks, p.packets, p.bad_packets);
    }
    let ts = &d.ts;
    println!("  TS {:?} network {:?} {:?}, {} packets, {} errors, UTC {:?}", ts.ts_id.map(|_| "****"), ts.network_id.map(id), ts.network_name, ts.packets, ts.errors, ts.utc);
    for s in &ts.services {
        println!("  service {:5} {:?} by {:?} type {:?} {:?}{} now {:?}", s.id, s.name, s.provider, s.kind, s.streams, if s.scrambled { " scrambled" } else { "" }, s.now);
    }
}
