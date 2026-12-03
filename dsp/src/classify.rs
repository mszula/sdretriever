//! From features to "what is this", with the evidence behind it. Nothing here looks at the carrier frequency:
//! band plans differ between countries, so the frequency only enters later, in the UI, as a regional hint.
//!
//! Classes and evidence are stable keys with numbers; turning them into sentences (and languages) is the UI's job.

use serde::Serialize;

use crate::features::Features;

#[derive(Clone, Debug, Serialize)]
pub struct Evidence {
    pub key: &'static str,
    pub value: f32,
    /// Free detail (an OFDM standard name, levels).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Classification {
    /// e.g. "fm_broadcast", "ofdm_lte", "fsk_packets"; see `class_of`.
    pub class: &'static str,
    /// Broad family for grouping: "broadcast", "cellular", "tv", "wifi", "aviation", "data", "voice", "carrier",
    /// "unknown".
    pub family: &'static str,
    pub confidence: f32,
    pub evidence: Vec<Evidence>,
}

fn ev(key: &'static str, value: f32) -> Evidence {
    Evidence { key, value, detail: None }
}

fn ev_d(key: &'static str, value: f32, detail: String) -> Evidence {
    Evidence { key, value, detail: Some(detail) }
}

pub fn classify(f: &Features) -> Classification {
    let e = &f.envelope;
    let mut evidence = vec![ev("width_hz", f.width_hz), ev("snr_db", f.snr_db)];
    let bursty = e.duty < 0.9;
    if bursty {
        evidence.push(ev("duty", e.duty));
        evidence.push(ev("burst_ms", e.burst_ms));
        if let Some(p) = e.period_ms {
            evidence.push(ev("period_ms", p));
        }
    }

    // a stereo pilot (and better still decoded RDS) is as sure as it gets for broadcast FM
    if let Some(fm) = &f.fm {
        evidence.push(ev("pilot_snr_db", fm.pilot_snr_db));
        evidence.push(ev("deviation_khz", fm.deviation_khz));
        if fm.rds_groups > 0 {
            evidence.push(ev("rds_groups", fm.rds_groups as f32));
            return Classification { class: "fm_broadcast", family: "broadcast", confidence: 0.99, evidence };
        }
        if fm.pilot_snr_db > 10.0 {
            return Classification { class: "fm_broadcast", family: "broadcast", confidence: 0.9, evidence };
        }
        if e.cv < 0.25 && fm.deviation_khz > 10.0 && !bursty {
            return Classification { class: "fm_broadcast_mono", family: "broadcast", confidence: 0.5, evidence };
        }
    }

    if let Some(o) = &f.ofdm {
        evidence.push(ev_d("ofdm_tu_us", o.tu_us, o.matches.join(", ")));
        if let Some(tg) = o.tg_us {
            evidence.push(ev("ofdm_tg_us", tg));
        }
        evidence.push(ev("ofdm_score", o.score));
        let has = |s: &str| o.matches.iter().any(|m| m.contains(s));
        let (class, family) = if has("LTE") || has("5G") {
            ("ofdm_lte_nr", "cellular")
        } else if has("Wi-Fi") {
            ("ofdm_wifi", "wifi")
        } else if has("DAB") {
            ("ofdm_dab", "broadcast")
        } else if has("DVB-T") || has("ISDB-T") {
            ("ofdm_dvbt", "tv")
        } else {
            ("ofdm", "unknown")
        };
        let confidence = if o.tg_us.is_some() { 0.85 } else { 0.65 };
        return Classification { class, family, confidence, evidence };
    }

    // Wi-Fi access points announce themselves every 100 TU = 102.4 ms (whatever the modulation: 802.11b DSSS
    // beacons in 2.4 GHz look like any other packet otherwise)
    if let Some(p) = e.period_ms.filter(|_| bursty && e.burst_ms < 5.0) {
        if let Some(k) = (1..=3).find(|&k| (p - 102.4 * k as f32).abs() < 0.8 * k as f32) {
            evidence.push(ev("wifi_beacon_ms", 102.4 * k as f32));
            return Classification { class: "wifi_beacons", family: "wifi", confidence: 0.75, evidence };
        }
    }

    if let Some(k) = &f.fsk {
        evidence.push(ev_d("fsk_levels", k.levels as f32, format!("{}-FSK", k.levels)));
        evidence.push(ev("fsk_deviation_hz", k.deviation_hz));
        if let Some(r) = k.symbol_rate {
            evidence.push(ev("symbol_rate", r));
        }
        let class = if bursty { "fsk_packets" } else { "fsk_continuous" };
        return Classification { class, family: "data", confidence: 0.75, evidence };
    }

    if f.carrier_db > 10.0 {
        evidence.push(ev("carrier_db", f.carrier_db));
        if f.width_hz < 3e3 && e.cv < 0.05 {
            return Classification { class: "carrier", family: "carrier", confidence: 0.6, evidence };
        }
        if f.width_hz < 30e3 {
            evidence.push(ev("envelope_cv", e.cv));
            return Classification { class: "am", family: "voice", confidence: 0.6, evidence };
        }
    }

    evidence.push(ev("envelope_cv", e.cv));
    if e.cv < 0.2 && f.width_hz < 50e3 {
        let class = if bursty { "narrow_constant_bursts" } else { "narrow_constant" };
        return Classification { class, family: "unknown", confidence: 0.4, evidence };
    }
    if bursty && e.period_ms.is_some() {
        return Classification { class: "tdma_bursts", family: "unknown", confidence: 0.4, evidence };
    }
    Classification { class: "unknown", family: "unknown", confidence: 0.2, evidence }
}

/// The LTE decoder found PSS and SSS: the class is now certain, and the cells go into the evidence.
pub fn confirm_lte(c: &mut Classification, carriers: &[crate::lte::Carrier]) {
    c.class = "lte";
    c.family = "cellular";
    c.confidence = 0.98;
    let pcis: Vec<String> = carriers.iter().flat_map(|k| k.cells.iter().map(|x| x.pci.to_string())).collect();
    c.evidence.push(ev_d("lte_cells", pcis.len() as f32, pcis.join(", ")));
}

/// Mode S frames with a good CRC from an aircraft (an extended squitter, or the same address in two all-call
/// replies).
pub fn confirm_adsb(c: &mut Classification, r: &crate::adsb::Report) {
    c.class = "adsb";
    c.family = "aviation";
    c.confidence = 0.99;
    c.evidence.push(ev_d("adsb_frames", r.frames as f32, format!("{:.1}", r.seconds)));
    c.evidence.push(ev("adsb_aircraft", r.aircraft.len() as f32));
}

/// A TETRA synchronisation block whose CRC holds: the cell has introduced itself (network and colour code).
pub fn confirm_tetra(c: &mut Classification, cell: &crate::tetra::Cell) {
    c.class = "tetra";
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev_d("tetra_bsch", cell.good as f32, format!("{:.1}", cell.seconds)));
}

/// A DECT base's synchronisation field and A-fields with a good R-CRC (a cordless phone's base station).
pub fn confirm_dect(c: &mut Classification, r: &crate::dect::Report) {
    c.class = "dect";
    c.family = "voice";
    c.confidence = if r.crc_ok > 0 { 0.99 } else { 0.8 };
    c.evidence.push(ev_d("dect_sync", r.syncs as f32, format!("{}", r.crc_ok)));
}

/// An AM channel looked at for speech: audio power with the rhythm of syllables and pauses makes it voice.
pub fn confirm_am(c: &mut Classification, r: &crate::am::Report) {
    if r.speech {
        c.class = "am_voice";
        c.family = "voice";
        c.confidence = 0.85;
        c.evidence.push(ev("am_speech", r.modulation));
        c.evidence.push(ev("am_carrier_share", r.carrier_share));
    } else {
        c.evidence.push(ev("am_no_speech", r.rhythm));
    }
}

/// Bluetooth LE advertising packets with a good CRC: the access address, the whitening and the CRC all have to
/// agree, so one packet is proof enough.
pub fn confirm_ble(c: &mut Classification, r: &crate::ble::Report) {
    c.class = "ble";
    c.family = "data";
    c.confidence = 0.99;
    c.evidence.push(ev_d("ble_packets", r.packets as f32, format!("{:.1}", r.seconds)));
    c.evidence.push(ev_d("ble_devices", r.devices.len() as f32, r.radios.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::analyze;
    use crate::filter::cs8_to_complex;
    use crate::rds_synth::{SynthStation, synth_cs8};
    use rustfft::num_complex::Complex32;

    #[test]
    fn synthetic_fm_station_is_broadcast_fm_with_rds() {
        let fs = 2.28e6;
        let cs8 = synth_cs8(fs, 1.5, &[SynthStation::example(-500e3)], 0.03, 4);
        let c = classify(&analyze(&cs8_to_complex(&cs8), fs, -500e3, 200e3));
        assert_eq!(c.class, "fm_broadcast");
        assert!(c.confidence > 0.95);
        assert!(c.evidence.iter().any(|e| e.key == "rds_groups"));
    }

    #[test]
    fn packets_every_102_4_ms_are_wifi_beacons() {
        // 2 ms of noise-like modulation every 100 TU, 30 dB over the floor, as a 4.56 MS/s capture sees them
        let fs = 4.56e6;
        let mut seed = 7u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as f32 / (1u64 << 31) as f32) - 0.5
        };
        let n = (fs * 1.5) as usize;
        let (period, len) = ((fs * 0.1024) as usize, (fs * 0.002) as usize);
        let x: Vec<Complex32> = (0..n)
            .map(|i| {
                let a = if i % period < len { 1.0 } else { 0.03 };
                Complex32::new(a * rnd(), a * rnd())
            })
            .collect();
        let c = classify(&analyze(&x, fs, 0.0, 1.0e6));
        assert_eq!((c.class, c.family), ("wifi_beacons", "wifi"), "{c:?}");
    }

    #[test]
    fn noise_stays_unknown() {
        let fs = 2.28e6;
        let cs8 = synth_cs8(fs, 0.5, &[], 0.2, 4);
        let c = classify(&analyze(&cs8_to_complex(&cs8), fs, 0.0, 200e3));
        assert_eq!(c.family, "unknown", "{c:?}");
    }
}
