//! The app's recognition path (features → class → decoder confirmation) on a cs8 capture, natively:
//!   cargo run --release --example identify -- capture.cs8 FS CENTER_HZ TARGET_HZ WIDTH_HZ [SECONDS]
use sdretriever_dsp::classify::{classify, confirm_adsb, confirm_am, confirm_ble, confirm_dect, confirm_lte, confirm_tetra, confirm_wifi};
use sdretriever_dsp::features::analyze;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::lte::carriers_in;
use rustfft::num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let fs: f64 = a[1].parse().unwrap();
    let center: f64 = a[2].parse().unwrap();
    let target: f64 = a[3].parse().unwrap();
    let width: f64 = a[4].parse().unwrap();
    let secs: f64 = a.get(5).map_or(0.08, |v| v.parse().unwrap());
    let raw = std::fs::read(&a[0]).unwrap();
    let skip = (fs * 0.01) as usize * 2;
    let take = ((fs * secs) as usize * 2).min(raw.len() - skip);
    let mut iq = cs8_to_complex(&raw[skip..skip + take]);
    let mean = iq.iter().sum::<Complex32>() / iq.len() as f32;
    for v in &mut iq {
        *v -= mean;
    }
    let t = std::time::Instant::now();
    let f = analyze(&iq, fs, target - center, width);
    let mut c = classify(&f);
    let t_features = t.elapsed().as_millis();
    let off = target - center;
    let lte = if c.class == "ofdm_lte_nr" { carriers_in(&iq, fs, center, off - width / 2.0, off + width / 2.0) } else { Vec::new() };
    if lte.iter().any(|l| !l.cells.is_empty()) {
        confirm_lte(&mut c, &lte);
    }
    let adsb = if fs >= 2.0e6 && f.envelope.duty < 0.5 && f.envelope.burst_ms <= 0.5 && f.width_hz >= 0.5e6 {
        sdretriever_dsp::adsb::report(&iq, fs, center, target - center)
    } else {
        None
    };
    if let Some(r) = &adsb {
        confirm_adsb(&mut c, r);
    }
    let ble = if adsb.is_none() && fs >= 2.0e6 && f.envelope.duty < 0.9 && (0.3e6..=3.0e6).contains(&(f.width_hz as f64)) {
        sdretriever_dsp::ble::report(&iq, fs, target - center)
    } else {
        None
    };
    if let Some(r) = &ble {
        confirm_ble(&mut c, r);
    }
    let tetra = if (10e3..=40e3).contains(&(f.width_hz as f64)) { sdretriever_dsp::tetra::cell(&iq, fs, target - center) } else { None };
    if let Some(cell) = &tetra {
        confirm_tetra(&mut c, cell);
    }
    let dect = if adsb.is_none() && ble.is_none() && fs >= 3.0e6 && f.envelope.duty < 0.9 && (0.5e6..=2.5e6).contains(&(f.width_hz as f64)) {
        sdretriever_dsp::dect::report(&iq, fs, target - center).filter(|r| r.crc_ok > 0 || !r.bases.is_empty())
    } else {
        None
    };
    if let Some(r) = &dect {
        confirm_dect(&mut c, r);
    }
    let am = if tetra.is_none() && f.width_hz < 30e3 && !c.class.starts_with("fm_broadcast") {
        sdretriever_dsp::am::analyse(&iq, fs, sdretriever_dsp::am::carrier_offset(&iq, fs, target - center))
    } else {
        None
    };
    if let Some(r) = &am {
        confirm_am(&mut c, r, target);
    }
    // as wasm.rs: the 2.4 GHz channel nearest the target (the app tries its neighbours too)
    let wifi = if adsb.is_none() && ble.is_none() && (fs - 20e6).abs() < 1.0 && (2400e6..2500e6).contains(&target) {
        let ch = sdretriever_dsp::wifi::channel_of(target);
        sdretriever_dsp::wifi::report(&iq, fs, sdretriever_dsp::wifi::channel_hz(ch) - center)
    } else {
        None
    };
    if let Some(r) = &wifi {
        confirm_wifi(&mut c, r);
    }
    println!("class {} ({:.2}), features {} ms, total {} ms", c.class, c.confidence, t_features, t.elapsed().as_millis());
    if let Some(r) = &wifi {
        println!("  Wi-Fi: {} DSSS bursts, {} frames", r.dsss, r.frames);
        for n in &r.networks {
            println!("    {} {:?} ch {:?} {} {:?} ×{}", n.bssid, n.ssid, n.channel, n.security, n.standards, n.beacons);
        }
    }
    if let Some(r) = &am {
        println!("  AM: {r:?}");
    }
    if let Some(r) = &dect {
        println!("  DECT {} syncs, {} good R-CRC, bases {:?}", r.syncs, r.crc_ok, r.bases.iter().map(|b| &b.rfpi).collect::<Vec<_>>());
    }
    if let Some(cell) = tetra {
        println!("  TETRA MCC {} MNC {} colour {}, {}/{} sync bursts, {:?}", cell.mcc, cell.mnc, cell.colour, cell.good, cell.bursts, cell.sysinfo);
    }
    if let Some(r) = adsb {
        println!("  Mode S: {} frames in {:.1} s", r.frames, r.seconds);
        for a in r.aircraft {
            println!("    {} {:?} {:?} ft {:?} {:?}", a.icao, a.callsign, a.altitude_ft, a.lat, a.lon);
        }
    }
    if let Some(r) = ble {
        println!("  BLE {} packets in {:.1} s, {} devices, ≈{} radios", r.packets, r.seconds, r.devices.len(), r.radios);
        for d in r.devices {
            println!("    {} {} {} pkt {}", d.address, d.address_kind, d.packets, d.category);
        }
    }
    for l in lte {
        println!("  LTE {:.1} MHz (block {:.1} MHz) {:?} EARFCN {:?}", l.freq_hz / 1e6, l.occupied_hz / 1e6, l.band, l.earfcn);
        for cell in l.cells {
            println!("    PCI {} ({:.1} dB, SSS {}/{})", cell.pci, cell.above_db, cell.sss_votes, cell.sss_total);
        }
    }
}
