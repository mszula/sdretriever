//! Wi-Fi beacons (802.11b DSSS) in a cs8 capture at 20 MS/s:
//!   cargo run --release --example wifi -- capture.cs8 FC_MHz [CHANNEL]
//! Without a channel, every 2.4 GHz channel within the capture is tried. The demo's access points to a file:
//!   cargo run --release --example wifi -- --synth out.cs8 CHANNEL SECONDS
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::wifi::{FS, channel_hz, decode, explain, network_of, report};
use sdretriever_dsp::wifi_ofdm;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let ch: u8 = a[2].parse().unwrap();
        let secs: f64 = a[3].parse().unwrap();
        let aps = sdretriever_dsp::wifi::demo_aps(ch);
        std::fs::write(
            &a[1],
            sdretriever_dsp::wifi::synth_capture(&aps, FS, 0.0, 0.0, secs, 1),
        )
        .unwrap();
        return;
    }
    let fc: f64 = a[1].parse::<f64>().unwrap() * 1e6;
    let mut iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let channels: Vec<u8> = match a.get(2) {
        Some(c) => vec![c.parse().unwrap()],
        // 5 GHz: the capture is centred on the channel
        None if fc > 4e9 => vec![0],
        None => (1..=14).filter(|&c| (channel_hz(c) - fc).abs() <= 6e6).collect(),
    };
    for ch in channels {
        let off = if ch == 0 { 0.0 } else { channel_hz(ch) - fc };
        let t = std::time::Instant::now();
        let (frames, dsss) = decode(&iq, FS, off);
        println!(
            "channel {ch} ({:+.1} MHz): {dsss} DSSS bursts, {} good frames, {} ms",
            off / 1e6,
            frames.len(),
            t.elapsed().as_millis()
        );
        for (at, len, what) in explain(&iq, FS, off) {
            println!("  burst {at:9.1} µs, {len:6.0} µs: {what}");
        }
        for (at, len, what) in wifi_ofdm::explain(&iq, FS, off).into_iter().filter(|(_, _, w)| w != "no short training field") {
            println!("  OFDM {at:9.1} µs, {len:6.0} µs: {what}");
        }
        for f in &frames {
            let kind = (f.bytes[0] >> 2 & 3, f.bytes[0] >> 4);
            let n = network_of(f);
            println!(
                "  {:8.1} µs  {} Mb/s  {:5.1} dB  type {}/{:2}  {} B  {}",
                f.at_us,
                f.rate_mbps,
                f.level_db,
                kind.0,
                kind.1,
                f.bytes.len(),
                n.map_or(String::new(), |n| format!(
                    "{} {:?} ch {:?} {} {:?}",
                    n.bssid, n.ssid, n.channel, n.security, n.standards
                ))
            );
        }
        if let Some(r) = report(&iq, FS, off) {
            for n in r.networks {
                println!(
                    "  network {} {:?} ch {:?} {} {:?} {} beacons, {:.1} dB, local {}",
                    n.bssid,
                    n.ssid,
                    n.channel,
                    n.security,
                    n.standards,
                    n.beacons,
                    n.level_db,
                    n.local
                );
            }
        }
    }
}
