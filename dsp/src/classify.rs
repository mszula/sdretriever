//! From features to "what is this", with the evidence behind it. The class comes from what the signal looks like
//! and what decodes, never from a country's band plan (those differ, and enter only in the UI as a regional hint).
//! The frequency enters once, in `realistic`: a service is only named where it exists somewhere in the world.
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
        if fm.pilot_snr_db > crate::rds::MIN_PILOT_DB as f32 {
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
        // ISDB-T's mode 3 symbol is within a percent of DAB's mode I: a DAB block is 1.5 MHz wide, TV over 5
        let tv = (has("DVB-T") || has("ISDB-T")) && f.width_hz > 3e6;
        let (class, family) = if has("LTE") || has("5G") {
            ("ofdm_lte_nr", "cellular")
        } else if has("Wi-Fi") {
            ("ofdm_wifi", "wifi")
        } else if has("DAB") && !tv {
            ("ofdm_dab", "broadcast")
        } else if has("DVB-T") || has("ISDB-T") {
            ("ofdm_dvbt", "tv")
        } else {
            ("ofdm", "unknown")
        };
        let confidence = if o.tg_us.is_some() { 0.85 } else { 0.65 };
        return Classification { class, family, confidence, evidence };
    }
    // a carrier sweeping as a sawtooth at a steady rhythm: a jammer or a radar, named by where it sweeps (name_sweep)
    if let Some(s) = &f.sweep {
        evidence.push(ev("sweep_span_hz", s.span_hz));
        evidence.push(ev("sweep_period_us", s.period_s * 1e6));
        return Classification { class: "chirp", family: "unknown", confidence: 0.7, evidence };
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
        // read blind (blind.rs): the symbol rate from its spectral line, sharper than the run lengths, and GMSK by its
        // modulation index
        let blind = f.symbols.as_ref().filter(|s| s.index.is_some());
        let levels = if blind.is_some_and(|s| s.modulation == "gmsk") { "GMSK".to_string() } else { format!("{}-FSK", k.levels) };
        evidence.push(ev_d("fsk_levels", k.levels as f32, levels));
        evidence.push(ev("fsk_deviation_hz", k.deviation_hz));
        if let Some(r) = blind.map(|s| s.symbol_rate).or(k.symbol_rate) {
            evidence.push(ev("symbol_rate", r));
        }
        let class = if bursty { "fsk_packets" } else { "fsk_continuous" };
        return Classification { class, family: "data", confidence: 0.75, evidence };
    }

    // phase shift keying read blind: the order of its constellation and its symbol rate, not what it is
    if let Some(s) = f.symbols.as_ref().filter(|s| s.index.is_none()) {
        evidence.push(ev_d("modulation", s.line_db, crate::blind::shown(s.modulation).to_string()));
        evidence.push(ev("symbol_rate", s.symbol_rate));
        let class = if bursty { "psk_packets" } else { "psk_continuous" };
        return Classification { class, family: "data", confidence: 0.7, evidence };
    }

    if f.carrier_db > 10.0 {
        evidence.push(ev("carrier_db", f.carrier_db));
        // the noise on a weak line moves its envelope as shallow AM would: `am_depth` has that taken away
        if f.width_hz < 3e3 && f.am_depth.unwrap_or(e.cv) < 0.05 {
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

/// Named from the features alone, with no decoder's word: what blind analysis read may stand beside the name.
pub fn by_features(class: &str) -> bool {
    matches!(
        class,
        "fsk_packets" | "fsk_continuous" | "psk_packets" | "psk_continuous" | "narrow_constant" | "narrow_constant_bursts" | "tdma_bursts" | "unknown"
    )
}

/// Where the satellite navigation systems transmit, MHz: L5, E5a and B2a; E5b and B2b; L2; GLONASS G2; B3; E6; B1I;
/// L1, E1 and B1C; GLONASS G1.
const GNSS_MHZ: [f64; 9] = [1176.45, 1207.14, 1227.6, 1246.0, 1268.52, 1278.75, 1561.098, 1575.42, 1602.0];

/// A sweep across a satellite navigation signal is a GNSS jammer: those bands are the satellites' alone everywhere,
/// so no lawful transmitter sweeps there. On short waves, a sweep of 5 to 100 kHz over and over, 5 to 150 times a second,
/// is a radar that sees beyond the horizon, by the ionosphere: monitors of the amateur bands have measured 10 to 60 kHz
/// and 7 to 100 sweeps. `centre_hz` and `width_hz`: where the sweep was looked at.
pub fn name_sweep(c: &mut Classification, f: &Features, centre_hz: f64, width_hz: f64) {
    let Some(s) = f.sweep.as_ref().filter(|_| c.class == "chirp") else { return };
    let half = (s.span_hz as f64).max(width_hz) / 2.0;
    if let Some(&mhz) = GNSS_MHZ.iter().find(|&&m| (m * 1e6 - centre_hz).abs() < half) {
        (c.class, c.family, c.confidence) = ("gnss_jammer", "aviation", 0.8);
        c.evidence.push(ev("gnss_band", mhz as f32));
    }
    if (3e6..30e6).contains(&centre_hz) && (5e3..100e3).contains(&s.span_hz) && (1.0 / 150.0..0.2).contains(&s.period_s) {
        (c.class, c.family, c.confidence) = ("radar_oth", "aviation", 0.75);
    }
}

/// Navigation satellites, each found by its own code (GLONASS: on its own channel), strongest first in the evidence.
pub fn confirm_gnss(c: &mut Classification, band: crate::gnss::Band, sky: &crate::gnss::Sky) {
    c.class = band.class();
    c.family = "aviation";
    c.confidence = 0.99;
    // what the features saw is the noise over the satellites
    c.evidence.clear();
    let prns = sky.satellites.iter().map(|s| format!("{}{}", s.system.letter(), s.prn)).collect::<Vec<_>>().join(", ");
    c.evidence.push(ev_d("gnss_satellites", sky.satellites.len() as f32, prns));
}

/// The LTE decoder found PSS and SSS: the class is now certain, and the cells go into the evidence.
pub fn confirm_lte(c: &mut Classification, carriers: &[crate::lte::Carrier]) {
    c.class = "lte";
    c.family = "cellular";
    c.confidence = 0.98;
    let pcis: Vec<String> = carriers.iter().flat_map(|k| k.cells.iter().map(|x| x.pci.to_string())).collect();
    c.evidence.push(ev_d("lte_cells", pcis.len() as f32, pcis.join(", ")));
    // the cell's own system information: operator, tracking area and cell identity
    for k in carriers {
        if let Some(s) = k.cell.as_ref().and_then(|x| x.sib1.as_ref()) {
            let plmn = s.plmns.first().map(|p| format!("{}-{}", p.mcc, p.mnc)).unwrap_or_default();
            c.evidence.push(ev_d("lte_sib1", s.tac as f32, format!("{plmn} TAC {} eNB {}-{}", s.tac, s.enb_id, s.local_cell)));
        }
    }
}

/// 5G NR: a synchronisation block whose broadcast channel passed its CRC. On a carrier shared with LTE the class stays
/// LTE's and the 5G cell goes along.
pub fn confirm_nr(c: &mut Classification, cells: &[crate::nr::Cell]) {
    if c.class != "lte" {
        c.class = "nr";
        c.family = "cellular";
        c.confidence = 0.98;
    }
    let pcis: Vec<String> = cells.iter().map(|x| x.pci.to_string()).collect();
    c.evidence.push(ev_d("nr_cells", pcis.len() as f32, pcis.join(", ")));
    for s in cells.iter().filter_map(|x| x.sib1.as_ref()) {
        let plmn = s.plmns.first().map(|p| format!("{}-{}", p.mcc, p.mnc)).unwrap_or_default();
        let tac = s.tac.map_or(String::new(), |t| format!(" TAC {t}"));
        c.evidence.push(ev_d("nr_sib1", s.cell_id as f32, format!("{plmn}{tac} NCI {}", s.cell_id)));
    }
}

/// UMTS: cells whose scrambling code was found, and what the strongest one's broadcast channel said. In a target with LTE
/// in it as well the class stays LTE's and the 3G cells go along.
pub fn confirm_umts(c: &mut Classification, cells: &[crate::umts::Cell]) {
    if c.class != "lte" {
        c.class = "umts";
        c.family = "cellular";
        c.confidence = if cells.iter().any(|x| x.blocks > 0) { 0.99 } else { 0.95 };
    }
    let codes: Vec<String> = cells.iter().flat_map(|x| std::iter::once(&x.code).chain(&x.others)).map(|k| k.to_string()).collect();
    c.evidence.push(ev_d("umts_cells", codes.len() as f32, codes.join(", ")));
    for (x, p) in cells.iter().filter_map(|x| Some((x, x.plmn.as_ref()?))) {
        let lac = x.lac.map_or(String::new(), |l| format!(" LAC {l}"));
        let id = x.cell_id.map_or(String::new(), |id| format!(" CI {}-{}", id >> 16, id & 0xffff));
        c.evidence.push(ev_d("umts_sib", x.lac.unwrap_or(0) as f32, format!("{}-{}{lac}{id}", p.mcc, p.mnc)));
    }
}

/// NB-IoT: a cell's synchronisation signals, and its system information when the capture was long enough for it.
pub fn confirm_nbiot(c: &mut Classification, cell: &crate::nbiot::Cell) {
    c.class = "nbiot";
    c.family = "cellular";
    c.confidence = if cell.mib { 0.99 } else { 0.9 };
    let pcis: Vec<String> = std::iter::once(&cell.pci).chain(&cell.others).map(|p| p.to_string()).collect();
    c.evidence.push(ev_d("nbiot_cell", cell.snr_db, pcis.join(", ")));
    if let (Some(p), Some(tac)) = (cell.plmns.first(), cell.tac) {
        let id = cell.cell_id.map_or(String::new(), |id| format!(" ECI {id}"));
        c.evidence.push(ev_d("nbiot_sib1", tac as f32, format!("{}-{} TAC {tac}{id}", p.mcc, p.mnc)));
    }
}

/// Where each service exists anywhere in the world, MHz (ITU allocations across all regions; generous).
fn service_ranges(class: &str) -> Option<&'static [(f64, f64)]> {
    Some(match class {
        // OIRT 65.8–74, Japan 76–95, the rest 87.5–108
        "fm_broadcast" | "fm_broadcast_mono" => &[(64.0, 110.0)],
        // Band III and L-band
        "ofdm_dab" | "dab" => &[(170.0, 242.0), (1450.0, 1495.0)],
        // aeronautical radionavigation: VOR across 108–117.975, localizers on the odd tenths of 108–111.975
        "vor" => &[(107.9, 118.1)],
        // base station transmit bands: 850, 900 (with E-GSM and the railways' GSM-R from 918), 1800, 1900
        "gsm" => &[(869.0, 894.0), (918.0, 960.0), (1805.0, 1880.0), (1930.0, 1990.0)],
        // professional radio: VHF, UHF and the 800/900 MHz bands
        "dmr" => &[(66.0, 88.0), (136.0, 174.0), (400.0, 480.0), (806.0, 941.0)],
        // amateur bands from 50 MHz up
        "dstar" | "ysf" | "m17" => &[(50.0, 54.0), (144.0, 148.0), (420.0, 450.0), (902.0, 928.0), (1240.0, 1300.0)],
        "p25" => &[(136.0, 174.0), (380.0, 512.0), (746.0, 941.0)],
        "nxdn" | "dpmr" => &[(66.0, 88.0), (136.0, 174.0), (380.0, 520.0), (806.0, 941.0)],
        // meteorological aids: 400.15–406 MHz (and 1675–1683 for older sondes); radio amateurs' balloons in their bands
        "radiosonde" => &[(144.0, 148.0), (400.0, 406.1), (420.0, 450.0), (902.0, 928.0), (1668.0, 1700.0)],
        // aeronautical VHF data links: 136.0–137 MHz in Europe, the airband elsewhere
        "vdl2" | "acars" => &[(118.0, 137.0)],
        // the aeronautical mobile bands on short waves
        "hfdl" => &[(2.8, 22.1)],
        // both channels, the same all over the world
        "ais" => &[(161.9, 162.1)],
        // analogue trunked networks: VHF with Band III, UHF, 800/900 MHz
        "mpt1327" => &[(66.0, 88.0), (136.0, 225.0), (300.0, 512.0), (806.0, 960.0)],
        // buses and trams to the traffic lights, on the voice channels of public transport
        "r09" => &[(66.0, 88.0), (136.0, 225.0), (300.0, 512.0)],
        // the networks of police, rescue services and utilities, wherever land mobile radio works
        "tetrapol" => &[(66.0, 88.0), (136.0, 225.0), (300.0, 512.0), (806.0, 960.0)],
        // VHF channel 70
        "dsc" => &[(156.5, 156.55)],
        "sarsat" => &[(405.9, 406.2)],
        "argos" => &[(401.5, 401.8)],
        // 121.5 and 243 MHz, and the channels near them for training
        "homing" => &[(117.9, 137.1), (225.0, 260.0)],
        // the long, medium and short wave broadcasting bands, 148.5 kHz to 26.1 MHz (DRM's modes A to D; mode E, for
        // VHF, is not read)
        "drm" => &[(0.148, 26.2)],
        "cdr" | "hd_radio" => &[(87.0, 108.5)],
        "am_broadcast" => &[(0.148, 26.2)],
        // analogue TV from band I to the top of UHF, and amateur TV in AM on 23 cm
        "analog_tv" => &[(41.0, 960.0), (1240.0, 1300.0)],
        // video in FM: amateur TV from 70 cm up, wireless cameras and FPV on 0.9–1.4, 2.4, 3.3 and 5–6 GHz
        "fm_video" => &[(420.0, 450.0), (900.0, 1400.0), (2300.0, 2500.0), (3100.0, 3500.0), (4900.0, 6100.0)],
        // 9600 bit/s packet: the amateur bands from 2 m up, where satellites send their telemetry too
        "packet" => &[(144.0, 148.0), (219.0, 225.0), (420.0, 450.0), (902.0, 928.0), (1240.0, 1300.0)],
        "ils_loc" => &[(107.9, 112.1)],
        "ils_gs" => &[(328.9, 335.3)],
        "marker" => &[(74.9, 75.1)],
        "ndb" => &[(0.19, 0.535)],
        // Bands I, III, IV/V (up to 960 where UHF TV still reaches)
        "ofdm_dvbt" | "dvbt2" | "dvbt" | "isdbt" | "atsc" | "atsc3" | "dtmb" => &[(45.0, 90.0), (170.0, 240.0), (460.0, 960.0)],
        "ofdm_wifi" | "wifi_beacons" => &[(750.0, 930.0), (2390.0, 2500.0), (4900.0, 7125.0)],
        // but for the band of cars and roadside units, whose C-V2X has LTE's symbol and no base stations
        "ofdm_lte_nr" | "lte" | "nr" | "nbiot" => &[(410.0, 5895.0), (5925.0, 7125.0)],
        // base stations of every FDD band
        "umts" => &[(728.0, 960.0), (1475.0, 1511.0), (1805.0, 1990.0), (2110.0, 2170.0), (2620.0, 2690.0), (3510.0, 3590.0)],
        "adsb" => &[(1085.0, 1095.0)],
        "ble" | "btc" => &[(2398.0, 2485.0)],
        // 802.11b DSSS exists only in 2.4 GHz
        "wifi_dsss" => &[(2398.0, 2500.0)],
        "wifi" => &[(2398.0, 2500.0), (4900.0, 7125.0)],
        "tetra" => &[(380.0, 470.0), (805.0, 935.0)],
        "dect" => &[(1875.0, 1935.0)],
        "lora" => &crate::lora::BANDS,
        // mode N in the 169.4 MHz band, modes T and C at 868.95 MHz
        "wmbus" => &[(169.4, 169.475), (863.0, 870.0)],
        "adsl" => &[(863.0, 870.0)],
        "wpan" => &[(2400.0, 2485.0)],
        // India and Europe; the Americas, Australia and East Asia
        "zwave" => &[(865.0, 870.0), (908.0, 927.0)],
        // India, Europe, Russia; the Americas, Asia and the Pacific
        "sigfox" => &[(865.0, 869.0), (902.0, 902.4), (920.6, 923.5)],
        "elrs" => &[(423.0, 438.5), (862.9, 870.0), (902.3, 927.7)],
        // paging: low VHF, VHF, UHF, and the narrowband PCS and paging bands of 900 MHz
        "pocsag" | "flex" => &[(25.0, 54.0), (66.0, 88.0), (136.0, 175.0), (400.0, 512.0), (901.0, 902.0), (929.0, 932.0), (940.0, 941.0)],
        // North America's end-of-train channel (and the head's)
        "eot" => &[(452.9, 453.0), (457.9, 458.0)],
        "uat" => &[(977.0, 979.0)],
        // the satellites' band of 137-138 MHz
        "meteor_lrpt" | "orbcomm" => &[(137.0, 138.0)],
        // and the one that geostationary weather satellites share
        "geosat" => &[(1670.0, 1710.0)],
        // analogue two-way radio: CB and low VHF, VHF with marine, 1.25 m, UHF with PMR and FRS, 800/900 MHz, 23 cm
        "fm_voice" | "sstv" => &[(25.0, 88.0), (136.0, 174.0), (216.0, 225.0), (380.0, 512.0), (806.0, 960.0), (1240.0, 1300.0)],
        // the short waves, and radio amateurs' bands above them, the one of their satellites included
        "ssb_voice" => &[(1.6, 30.0), (50.0, 54.0), (144.0, 148.0), (219.0, 225.0), (420.0, 450.0), (1240.0, 1300.0), (2300.0, 2450.0)],
        // ICAO's DME band
        "dme" | "tacan" => &[(960.0, 1215.0)],
        "iridium" => &[(1616.0, 1626.5)],
        "gps" => &[(1575.0, 1576.0)],
        "beidou" => &[(1559.0, 1563.2)],
        "glonass" => &[(1597.5, 1606.0)],
        "gnss_jammer" => &[(1164.0, 1300.0), (1559.0, 1610.0)],
        // radars: secondary radar's interrogations, L band, S band, C band (of what the radios reach)
        "ssr" => &[(1029.0, 1031.0)],
        "radar_surveillance" => &[(1215.0, 1400.0), (2690.0, 3100.0)],
        "radar_marine" => &[(2900.0, 3100.0)],
        "radar_weather" => &[(2700.0, 3000.0), (5250.0, 5850.0)],
        // short waves, which come back from the ionosphere
        "radar_oth" => &[(3.0, 30.0)],
        "radar" => &[(1029.0, 1031.0), (1215.0, 1400.0), (2690.0, 3100.0), (5250.0, 5850.0)],
        // 802.11p (ITS-G5 and DSRC) and C-V2X
        "v2x" => &[(5850.0, 5925.0)],
        _ => return None,
    })
}

/// Classes a decoder confirmed: their content is real even where the frequency is not, which on a HackRF means a
/// mirror image of a strong signal elsewhere.
const DECODED: &[&str] = &["lte", "adsb", "ble", "tetra", "dect", "wifi", "wifi_beacons", "dab", "dvbt2", "dvbt", "isdbt", "atsc", "atsc3", "dtmb", "fm_broadcast", "vor", "ils_loc", "ils_gs", "marker", "ndb", "gsm", "dmr", "radiosonde", "vdl2", "lora", "wmbus", "nr", "umts", "acars", "hfdl", "wpan", "ais", "zwave", "sigfox", "elrs", "dstar", "ysf", "p25", "nxdn", "dpmr", "m17", "nbiot", "btc", "adsl", "pocsag", "flex", "eot", "uat", "meteor_lrpt", "geosat", "dvbs", "dvbs2", "orbcomm", "fm_voice", "sstv", "dme", "tacan", "iridium", "v2x", "mpt1327", "r09", "tetrapol", "dsc", "sarsat", "argos", "homing", "packet", "gps", "beidou", "glonass", "drm", "cdr", "hd_radio", "analog_tv", "fm_video"];

/// Whether the service of a class is on `freq_hz` anywhere in the world.
pub fn exists(class: &str, freq_hz: f64) -> bool {
    service_ranges(class).is_none_or(|r| r.iter().any(|&(lo, hi)| (lo..=hi).contains(&(freq_hz / 1e6))))
}

/// Keeps the class realistic for `freq_hz`. A class known only from its looks, outside every range its service has
/// anywhere, falls back to a technical description; a decoded one stays and is marked as a probable image.
pub fn realistic(c: &mut Classification, freq_hz: f64) {
    let Some(ranges) = service_ranges(c.class) else { return };
    let mhz = freq_hz / 1e6;
    if ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&mhz)) {
        return;
    }
    let decoded = DECODED.contains(&c.class) && (c.class != "fm_broadcast" || c.evidence.iter().any(|e| e.key == "rds_groups"));
    if decoded {
        // the content is real but the place is not: not a member of its service's group here
        c.confidence = c.confidence.min(0.6);
        c.family = "unknown";
        c.evidence.push(ev("image_suspect", mhz as f32));
        return;
    }
    c.evidence.push(ev_d("out_of_service_range", mhz as f32, c.class.to_string()));
    (c.class, c.family) = match c.class {
        "fm_broadcast" | "fm_broadcast_mono" => ("fm_wide", "unknown"),
        "wifi_beacons" | "wifi_dsss" => ("tdma_bursts", "unknown"),
        _ => ("ofdm", "unknown"),
    };
    c.confidence = c.confidence.min(0.5);
}

/// Mode S frames with a good CRC from an aircraft (an extended squitter, or the same address in two all-call
/// replies).
/// Mode A/C replies (a code heard three times, framed by its two pulses) say the same of a transponder without Mode S.
pub fn confirm_adsb(c: &mut Classification, r: &crate::adsb::Report) {
    c.class = "adsb";
    c.family = "aviation";
    c.confidence = if r.aircraft.is_empty() { 0.97 } else { 0.99 };
    if !r.aircraft.is_empty() {
        c.evidence.push(ev_d("adsb_frames", r.frames as f32, format!("{:.1}", r.seconds)));
        c.evidence.push(ev("adsb_aircraft", r.aircraft.len() as f32));
    }
    if !r.mode_ac.is_empty() {
        let codes = r.mode_ac.iter().take(4).map(|m| m.code.as_str()).collect::<Vec<_>>().join(", ");
        c.evidence.push(ev_d("modeac_codes", r.mode_ac.len() as f32, codes));
    }
}

/// A TETRA synchronisation block whose CRC holds: the cell has introduced itself (network and colour code).
pub fn confirm_tetra(c: &mut Classification, cell: &crate::tetra::Cell) {
    c.class = "tetra";
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev_d("tetra_bsch", cell.good as f32, format!("{:.1}", cell.seconds)));
}

/// An aeronautical radio beacon: a VOR (a 30 Hz reference on a 9960 Hz subcarrier against 30 Hz AM), an ILS localizer or
/// glide path (90 and 150 Hz), a marker (a keyed tone) or an NDB (its name alone), with its Morse name when that came
/// through.
pub fn confirm_vor(c: &mut Classification, r: &crate::vor::Report) {
    match r.kind {
        Some("vor") => {
            c.class = "vor";
            c.evidence.push(ev("vor_radial", r.radial_deg.unwrap_or(0.0) as f32));
        }
        Some("ils") => {
            c.class = "ils_loc";
            c.evidence.push(ev("ils_ddm", r.ddm.unwrap_or(0.0)));
        }
        Some("gs") => {
            c.class = "ils_gs";
            c.evidence.push(ev("gs_tones", r.loc90 + r.loc150));
        }
        Some(k @ ("outer" | "middle" | "inner")) => {
            c.class = "marker";
            c.evidence.push(ev_d("marker_tone", 0.0, k.to_string()));
        }
        Some("ndb") => c.class = "ndb",
        _ => return,
    }
    c.family = "aviation";
    c.confidence = if r.ident.is_some() { 0.99 } else { 0.9 };
    if let Some(id) = &r.ident {
        c.evidence.push(ev_d("navaid_ident", r.idents.len() as f32, id.clone()));
    }
}

/// DMR: bursts with a 48-bit sync pattern (repeater, radio or direct mode); calls when a voice header's
/// Reed–Solomon check held.
pub fn confirm_dmr(c: &mut Classification, s: &crate::dmr::Summary) {
    c.class = "dmr";
    c.family = "voice";
    c.confidence = if s.calls.is_empty() && s.colour_codes.is_empty() { 0.9 } else { 0.99 };
    c.evidence.push(ev_d("dmr_sync", s.bursts as f32, s.sources.join(",")));
    if let Some(cc) = s.colour_codes.first() {
        c.evidence.push(ev("dmr_cc", *cc as f32));
    }
    if !s.calls.is_empty() {
        c.evidence.push(ev("dmr_calls", s.calls.len() as f32));
    }
}

/// D-STAR, YSF or P25: frames whose own check held. Never two of them on one channel at once, so the first counts.
pub fn confirm_voice(c: &mut Classification, s: &crate::voice::Summary) {
    let Some(mode) = s.modes.first() else { return };
    c.class = match *mode {
        "D-STAR" => "dstar",
        "YSF" => "ysf",
        "NXDN" => "nxdn",
        "dPMR" => "dpmr",
        "M17" => "m17",
        _ => "p25",
    };
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev_d("voice_frames", s.frames as f32, mode.to_string()));
    if !s.calls.is_empty() {
        c.evidence.push(ev("voice_calls", s.calls.len() as f32));
    }
}

/// VDL Mode 2: bursts whose AVLC frames passed their CRC, from aircraft and ground stations.
pub fn confirm_vdl2(c: &mut Classification, s: &crate::vdl2::Summary) {
    c.class = "vdl2";
    c.family = "aviation";
    c.confidence = 0.99;
    let aircraft = s.stations.iter().filter(|x| x.kind == "aircraft").count();
    c.evidence.push(ev_d("vdl2_frames", s.frames as f32, aircraft.to_string()));
}

/// ACARS on VHF: messages whose block check held, from aircraft and to them.
pub fn confirm_acars(c: &mut Classification, s: &crate::acars::Summary) {
    c.class = "acars";
    c.family = "aviation";
    c.confidence = 0.99;
    c.evidence.push(ev_d("acars_messages", s.count as f32, s.aircraft.len().to_string()));
}

/// HFDL: bursts whose check sequences held, from aircraft over oceans and the stations they talk to.
pub fn confirm_hfdl(c: &mut Classification, s: &crate::hfdl::Summary) {
    c.class = "hfdl";
    c.family = "aviation";
    c.confidence = 0.99;
    let stations: Vec<String> = s.stations.iter().map(|x| x.name.map_or(format!("#{}", x.id), str::to_string)).collect();
    c.evidence.push(ev_d("hfdl_bursts", s.bursts as f32, stations.join(", ")));
}

/// AIS: messages with a good CRC, from ships, shore stations and buoys.
pub fn confirm_ais(c: &mut Classification, s: &crate::ais::Summary) {
    c.class = "ais";
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev_d("ais_messages", s.messages as f32, s.ships.len().to_string()));
}

/// A trunked network's control channel: slots whose codewords held and that named the same system.
pub fn confirm_mpt1327(c: &mut Classification, r: &crate::mpt1327::Report) {
    c.class = "mpt1327";
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev_d("mpt1327_slots", r.slots as f32, r.system.to_string()));
}

/// Buses and trams that ask for green: telegrams whose check held.
pub fn confirm_r09(c: &mut Classification, r: &crate::r09::Report) {
    c.class = "r09";
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev("r09_telegrams", r.telegrams.len() as f32));
}

/// TETRAPOL: frames whose code and check held, and the network where the cell named it.
pub fn confirm_tetrapol(c: &mut Classification, r: &crate::tetrapol::Report) {
    c.class = "tetrapol";
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev_d("tetrapol_frames", (r.data + r.speech) as f32, r.frames.to_string()));
}

/// Digital selective calling: calls whose ten-bit characters, both copies and the closing check character agree.
pub fn confirm_dsc(c: &mut Classification, r: &crate::dsc::Report) {
    c.class = "dsc";
    c.family = "voice";
    c.confidence = 0.99;
    let mut stations: Vec<&str> = r.calls.iter().map(|k| k.from.as_str()).collect();
    stations.sort_unstable();
    stations.dedup();
    c.evidence.push(ev_d("dsc_calls", r.calls.len() as f32, stations.len().to_string()));
}

/// What rescuers home in on: a tone that slides one way, over and over.
pub fn confirm_homing(c: &mut Classification, b: &crate::homing::Beacon) {
    c.class = "homing";
    c.family = "voice";
    c.confidence = 0.97;
    c.evidence.push(ev_d("homing_slides", b.rate as f32, format!("{} {}", b.from_hz, b.to_hz)));
}

/// DRM: FAC blocks whose CRC-8 held and that agree with each other, or one borne out by an SDC block's CRC-16.
pub fn confirm_drm(c: &mut Classification, r: &crate::drm::Report) {
    c.class = "drm";
    c.family = "broadcast";
    c.confidence = 0.99;
    c.evidence.push(ev_d("drm_blocks", r.fac_ok as f32, r.sdc_ok.to_string()));
}

/// CDR: subframes whose system information passed its CRC-6 and agreed with the bands that the beacon was found in.
pub fn confirm_cdr(c: &mut Classification, r: &crate::cdr::Report) {
    c.evidence.retain(|e| !e.key.starts_with("ofdm_") && e.key != "modulation");
    c.class = "cdr";
    c.family = "broadcast";
    c.confidence = 0.99;
    c.evidence.push(ev_d("cdr_subframes", r.subframes as f32, r.subframes_total.to_string()));
}

/// One of HD Radio's sidebands, found apart from the FM station between them: its station information passed the CRC.
pub fn confirm_hd_radio(c: &mut Classification, r: &crate::hdradio::Station) {
    c.evidence.retain(|e| !e.key.starts_with("ofdm_") && e.key != "modulation");
    c.class = "hd_radio";
    c.family = "broadcast";
    c.confidence = 0.99;
    c.evidence.push(ev("hd_blocks", r.blocks as f32));
}

/// Packet radio at 9600 bit/s: AX.25 frames, descrambled, whose FCS held.
pub fn confirm_packet(c: &mut Classification, r: &crate::g3ruh::Report) {
    c.class = "packet";
    c.family = "data";
    c.confidence = 0.99;
    let mut stations: Vec<&str> = r.packets.iter().map(|p| p.source.as_str()).collect();
    stations.sort_unstable();
    stations.dedup();
    c.evidence.push(ev_d("packet_frames", r.packets.len() as f32, stations.join(", ")));
}

/// Zigbee or Thread: frames whose check sequence held, from the networks named in their headers.
pub fn confirm_wpan(c: &mut Classification, r: &crate::wpan::Report) {
    c.class = "wpan";
    c.family = "data";
    c.confidence = 0.99;
    c.evidence.push(ev_d("wpan_frames", r.packets as f32, r.networks.len().to_string()));
}

/// Bluetooth Classic: packets that begin with the same connection's access code.
pub fn confirm_btc(c: &mut Classification, r: &crate::btc::Report) {
    c.class = "btc";
    c.family = "data";
    c.confidence = 0.99;
    c.evidence.push(ev_d("btc_packets", r.packets as f32, r.piconets.len().to_string()));
}

/// ADS-L: packets whose CRC held, from aircraft that say where they are.
pub fn confirm_adsl(c: &mut Classification, r: &crate::adsl::Report) {
    c.class = "adsl";
    c.family = "aviation";
    c.confidence = 0.99;
    c.evidence.push(ev_d("adsl_packets", r.packets as f32, r.aircraft.len().to_string()));
}

/// Z-Wave: frames whose check held, from the networks named in their headers.
pub fn confirm_zwave(c: &mut Classification, r: &crate::zwave::Report) {
    c.class = "zwave";
    c.family = "data";
    c.confidence = 0.99;
    c.evidence.push(ev_d("zwave_frames", r.networks.iter().map(|n| n.frames).sum::<u32>() as f32, r.networks.len().to_string()));
}

/// Sigfox: frames whose CRC held, from the devices named in them.
pub fn confirm_sigfox(c: &mut Classification, r: &crate::sigfox::Report) {
    c.class = "sigfox";
    c.family = "data";
    c.confidence = 0.99;
    let devices: std::collections::BTreeSet<u32> = r.messages.iter().map(|m| m.id).collect();
    c.evidence.push(ev_d("sigfox_frames", r.messages.iter().map(|m| m.copies.len()).sum::<usize>() as f32, devices.len().to_string()));
}

/// ExpressLRS: packets whose CRCs agree on where they started from.
pub fn confirm_elrs(c: &mut Classification, r: &crate::elrs::Report) {
    c.class = "elrs";
    c.family = "data";
    c.confidence = 0.99;
    c.evidence.push(ev("elrs_packets", r.links.iter().map(|l| l.packets).sum::<usize>() as f32));
}

/// LoRa: a run of upchirps, the sync word and downchirps (nothing else chirps like that); a header whose checksum
/// held, or a whole packet with a good CRC, makes it certain.
pub fn confirm_lora(c: &mut Classification, r: &crate::lora::Report) {
    let Some(best) = r.packets.iter().max_by_key(|p| (p.crc_ok == Some(true), p.header)) else { return };
    c.class = "lora";
    c.family = "data";
    c.confidence = if best.header { 0.99 } else { 0.9 };
    c.evidence.push(ev_d("lora_packets", r.packets.len() as f32, format!("SF{} {} kHz", best.sf, best.bw_hz / 1e3)));
    if let Some(sw) = best.sync_word {
        c.evidence.push(ev_d("lora_sync", sw as f32, format!("0x{sw:02X}")));
    }
}

/// Pagers: POCSAG batches or FLEX frames whose words passed their BCH code, and how many pages they carried.
pub fn confirm_pager(c: &mut Classification, s: &crate::pager::Summary) {
    let Some(&protocol) = s.protocols.first() else { return };
    c.class = if protocol == crate::flex::MODE { "flex" } else { "pocsag" };
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev_d("pager_batches", s.batches as f32, format!("{protocol} {}", s.rates.first().copied().unwrap_or(0))));
    if s.pages > 0 {
        c.evidence.push(ev("pager_pages", s.pages as f32));
    }
}

/// An end-of-train device: packets whose check held, and how many devices sent them.
pub fn confirm_eot(c: &mut Classification, r: &crate::eot::Report) {
    c.class = "eot";
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev_d("eot_packets", r.packets as f32, r.units.len().to_string()));
}

/// A distress beacon: bursts whose code held, and what sent the last.
pub fn confirm_sarsat(c: &mut Classification, r: &crate::sarsat::Report) {
    c.class = "sarsat";
    c.family = "voice";
    c.confidence = 0.99;
    let bursts: u32 = r.beacons.iter().map(|b| b.bursts).sum();
    c.evidence.push(ev_d("sarsat_bursts", bursts as f32, r.beacons.last().map_or(String::new(), |b| b.beacon.id.clone())));
}

/// Platforms of Argos: bursts of the right shape, and whose the last was.
pub fn confirm_argos(c: &mut Classification, r: &crate::argos::Report) {
    c.class = "argos";
    c.family = "voice";
    c.confidence = 0.97;
    let bursts: u32 = r.platforms.iter().map(|p| p.bursts).sum();
    c.evidence.push(ev_d("argos_bursts", bursts as f32, r.platforms.last().map_or(String::new(), |p| p.id.clone())));
}

/// UAT: aircraft frames and ground uplinks whose Reed–Solomon code held.
pub fn confirm_uat(c: &mut Classification, r: &crate::uat::Report) {
    c.class = "uat";
    c.family = "aviation";
    c.confidence = 0.99;
    c.evidence.push(ev_d("uat_frames", r.frames as f32, r.aircraft.len().to_string()));
    if r.uplinks > 0 {
        c.evidence.push(ev("uat_uplinks", r.uplinks as f32));
    }
}

/// A Meteor satellite's LRPT: frames whose four Reed–Solomon words held.
pub fn confirm_meteor(c: &mut Classification, r: &crate::meteor::Report) {
    c.class = "meteor_lrpt";
    c.family = "aviation";
    c.confidence = 0.99;
    c.evidence.push(ev_d("lrpt_frames", r.frames as f32, r.apids.len().to_string()));
}

/// A geostationary weather satellite: frames whose four Reed–Solomon words held, and whose files they are.
pub fn confirm_geosat(c: &mut Classification, r: &crate::geosat::Report) {
    c.class = "geosat";
    c.family = "aviation";
    c.confidence = 0.99;
    c.evidence.push(ev_d("geosat_frames", r.frames as f32, r.satellite.clone().unwrap_or_else(|| r.name.into())));
}

/// DVB-S or DVB-S2: packets whose Reed–Solomon code held, or frames whose BCH code did.
pub fn confirm_dvbs(c: &mut Classification, r: &crate::dvbs::Report) {
    c.evidence.retain(|e| e.key != "modulation");
    let two = r.system == "DVB-S2";
    c.class = if two { "dvbs2" } else { "dvbs" };
    c.family = "tv";
    c.confidence = 0.99;
    c.evidence.push(ev_d(if two { "dvbs2_frames" } else { "dvbs_packets" }, r.good as f32, (r.good + r.bad).to_string()));
}

/// An Orbcomm satellite: packets whose check held, behind a synchronisation packet with the satellite's number.
pub fn confirm_orbcomm(c: &mut Classification, r: &crate::orbcomm::Report) {
    c.class = "orbcomm";
    c.family = "aviation";
    c.confidence = 0.99;
    let sats = r.satellites.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(", ");
    c.evidence.push(ev_d("orbcomm_packets", r.packets as f32, sats));
}

/// Analogue FM voice: a CTCSS tone or a DCS code under the audio (a radio's own squelch, so certain), a selective call, or
/// speech.
pub fn confirm_fm_voice(c: &mut Classification, r: &crate::nfm::Report) {
    c.class = "fm_voice";
    c.family = "voice";
    // a DCS word holds its Golay code, a CTCSS tone sits within a fraction of a hertz of a standard one
    c.confidence = if r.dcs.is_some() { 0.98 } else if r.ctcss_hz.is_some() || r.selcall.is_some() { 0.96 } else { 0.8 };
    if let Some(t) = r.ctcss_hz {
        c.evidence.push(ev("ctcss_hz", t));
    }
    if let Some(d) = r.dcs {
        c.evidence.push(ev_d("dcs_code", d.code as f32, format!("{:03}{}", d.code, if d.inverted { "I" } else { "" })));
    }
    if let Some(s) = &r.selcall {
        c.evidence.push(ev_d("selcall", s.tone_ms, s.system.into()));
    }
    if r.speech {
        c.evidence.push(ev("fm_speech", r.rhythm));
    }
    c.evidence.push(ev("deviation_khz", r.deviation_khz));
}

/// SSTV: a sound that is a single tone, with the pulses of one of its modes.
pub fn confirm_sstv(c: &mut Classification, r: &crate::sstv::Report) {
    c.class = "sstv";
    c.family = "voice";
    c.confidence = 0.97;
    c.evidence.push(ev_d("sstv_pulses", r.pulses as f32, r.mode.to_string()));
}

/// DME or TACAN: pulse pairs of the width and spacing ICAO gives, on a channel of the DME band.
pub fn confirm_dme(c: &mut Classification, r: &crate::dme::Report) {
    c.class = if r.tacan { "tacan" } else { "dme" };
    c.family = "aviation";
    c.confidence = 0.96;
    c.evidence.push(ev_d("dme_pairs", r.rate, format!("{}{} {:.0} µs", r.channel, r.mode, r.spacing_us)));
    if r.tacan {
        c.evidence.push(ev("tacan_15hz", r.depth15));
    }
}

/// A pulse radar: pulses that repeat, and what their interval, width and the antenna's turn say of the kind. Nothing
/// decodes a radar, so the kind stays a judgement by its features.
pub fn confirm_radar(c: &mut Classification, r: &crate::radar::Report) {
    c.class = match r.kind {
        "surveillance" => "radar_surveillance",
        "marine" => "radar_marine",
        "weather" => "radar_weather",
        "ssr" => "ssr",
        _ => "radar",
    };
    c.family = "aviation";
    c.confidence = if !r.jittered && r.pulses >= 50 { 0.9 } else { 0.8 };
    let pri = if r.jittered { "jitter".to_string() } else { r.pri_us.len().to_string() };
    c.evidence.push(ev_d("radar_prf", r.prf_hz, pri));
    if let Some(s) = r.rotation_s {
        c.evidence.push(ev("radar_rotation_s", s));
    } else if let Some(s) = r.slower_than_s {
        c.evidence.push(ev("radar_slower_s", s));
    }
    c.evidence.push(ev("radar_width_us", r.width_us));
    if !r.modes.is_empty() {
        c.evidence.push(ev_d("ssr_modes", r.modes.len() as f32, r.modes.join(", ")));
    }
}

/// Vehicles on 5.9 GHz. 802.11p: packets with a good FCS that carry GeoNetworking or WSMP and a message of the ITS
/// stack. C-V2X: an SCI with a good CRC.
pub fn confirm_v2x(c: &mut Classification, r: &crate::v2x::Report) {
    c.class = "v2x";
    c.family = "voice";
    c.confidence = 0.99;
    c.evidence.push(ev_d("v2x_packets", r.packets as f32, format!("{} {}", r.standard, r.stations.len())));
}

/// Iridium: bursts with the downlink's unique word, and ring alerts whose header held.
pub fn confirm_iridium(c: &mut Classification, r: &crate::iridium::Report) {
    c.class = "iridium";
    c.family = "aviation";
    c.confidence = if r.frames > 0 { 0.99 } else { 0.9 };
    if r.frames > 0 {
        let sats = r.satellites.iter().map(|s| s.id.to_string()).collect::<Vec<_>>().join(", ");
        c.evidence.push(ev_d("iridium_frames", r.frames as f32, sats));
    } else {
        c.evidence.push(ev("iridium_bursts", r.bursts as f32));
    }
}

/// Utility meters: wireless M-Bus telegrams whose address passed its CRC.
pub fn confirm_meters(c: &mut Classification, r: &crate::wmbus::Report) {
    c.class = "wmbus";
    c.family = "data";
    c.confidence = 0.99;
    c.evidence.push(ev_d("wmbus_telegrams", r.telegrams.len() as f32, r.telegrams[0].mode.to_string()));
}

/// A radiosonde: frames that passed their check, its make and serial number, and (with GPS) where it is.
pub fn confirm_sonde(c: &mut Classification, s: &crate::sonde::Sonde) {
    c.class = "radiosonde";
    c.family = "aviation";
    c.confidence = 0.99;
    c.evidence.push(ev_d("sonde_frames", s.frames as f32, format!("{} {}", s.model.as_deref().unwrap_or(s.kind), s.serial)));
    if let Some(alt) = s.last.alt_m {
        c.evidence.push(ev("sonde_alt", alt as f32));
    }
}

/// A radiosonde whose frames came through, but not yet its serial number: a DFM takes half a minute to spell it.
pub fn confirm_unnamed_sonde(c: &mut Classification, kind: &str) {
    c.class = "radiosonde";
    c.family = "aviation";
    c.confidence = 0.95;
    c.evidence.push(ev_d("sonde_unnamed", 1.0, kind.to_string()));
}

/// A GSM broadcast carrier: synchronisation bursts with a good CRC from one base station, and its System
/// Information when the Fire code held.
pub fn confirm_gsm(c: &mut Classification, r: &crate::gsm::Report) {
    c.class = "gsm";
    c.family = "cellular";
    c.confidence = if r.mcc.is_some() { 0.99 } else { 0.95 };
    c.evidence.push(ev_d("gsm_sch", r.sch_ok as f32, format!("{}{}", r.ncc.unwrap_or(0), r.bcc.unwrap_or(0))));
    if let (Some(mcc), Some(mnc)) = (&r.mcc, &r.mnc) {
        let cell = r.cell_id.map_or(String::new(), |ci| format!(", CI {ci}"));
        c.evidence.push(ev_d("gsm_cell", r.bcch_ok as f32, format!("{mcc}-{mnc}, LAC {}{cell}", r.lac.unwrap_or(0))));
    }
}

/// A DECT base's synchronisation field and A-fields with a good R-CRC (a cordless phone's base station).
pub fn confirm_dect(c: &mut Classification, r: &crate::dect::Report) {
    c.class = "dect";
    c.family = "voice";
    c.confidence = if r.crc_ok > 0 { 0.99 } else { 0.8 };
    c.evidence.push(ev_d("dect_sync", r.syncs as f32, format!("{}", r.crc_ok)));
}

/// Analogue video whose line rate and line sync were read: broadcast TV in AM, or video in FM (FPV and wireless
/// cameras, amateur TV), which goes with devices.
pub fn confirm_video(c: &mut Classification, r: &crate::video::Report) {
    let am = r.modulation == "am";
    c.class = if am { "analog_tv" } else { "fm_video" };
    c.family = if am { "tv" } else { "data" };
    c.confidence = 0.9;
    c.evidence.push(ev("video_lines", r.lines as f32));
    c.evidence.push(ev("video_sync_us", r.sync_us));
    if let Some(colour) = r.colour {
        c.evidence.push(ev_d("video_colour", 1.0, colour.to_string()));
    }
}

/// AM broadcasting exists only on the long, medium and short waves, up to the 11 m band.
const AM_BROADCAST_MAX_HZ: f64 = 26.1e6;

/// An AM channel looked at for speech: audio power with the rhythm of syllables and pauses makes it voice. Below
/// 26.1 MHz a carrier that never drops, with speech on it or audio that lies low as music's does and is no lone tone (a
/// beacon's Morse), and that varies as programme does, is a broadcaster; above, AM is voice (the airband, CB).
pub fn confirm_am(c: &mut Classification, r: &crate::am::Report, hz: f64) {
    let steady = r.carrier_share >= 0.99 && r.dropouts < 0.1 && r.carrier_line > 0.3;
    let music = r.modulation > 0.05 && r.tilt > 3.0 && r.tonal < 0.5 && r.rhythm > 0.3;
    if hz < AM_BROADCAST_MAX_HZ && steady && (r.speech || music) {
        c.class = "am_broadcast";
        c.family = "broadcast";
        c.confidence = 0.85;
        c.evidence.push(if r.speech { ev("am_speech", r.modulation) } else { ev("am_audio", r.modulation) });
        c.evidence.push(ev("am_carrier_share", r.carrier_share));
    } else if r.speech {
        c.class = "am_voice";
        c.family = "voice";
        c.confidence = 0.85;
        c.evidence.push(ev("am_speech", r.modulation));
        c.evidence.push(ev("am_carrier_share", r.carrier_share));
    } else {
        c.evidence.push(ev("am_no_speech", r.rhythm));
    }
}

/// A voice in single sideband: its pitch gives away the carrier that is not sent.
pub fn confirm_ssb(c: &mut Classification, r: &crate::ssb::Report) {
    c.class = "ssb_voice";
    c.family = "voice";
    c.confidence = 0.95;
    c.evidence.push(ev_d("ssb_pitch", r.pitch_hz, r.sideband.to_string()));
}

/// Bluetooth LE advertising packets with a good CRC: the access address, the whitening and the CRC all have to
/// agree, so one packet is proof enough.
pub fn confirm_ble(c: &mut Classification, r: &crate::ble::Report) {
    c.class = "ble";
    c.family = "data";
    c.confidence = 0.99;
    c.evidence.push(ev_d("ble_packets", r.packets as f32, format!("{:.1}", r.seconds)));
    // the packets that only point to where an advertisement goes on don't say whose they are
    if !r.devices.is_empty() {
        c.evidence.push(ev_d("ble_devices", r.devices.len() as f32, r.radios.to_string()));
    }
}

/// DAB frames: FIBs with a good CRC name the ensemble and its stations; a null symbol every 96 ms alone already
/// says DAB. Without a single null symbol, OFDM that only looked like DAB (a symbol of 1 ms) is something else:
/// interference repeating every millisecond (USB frames) gives the same cyclic-prefix correlation.
pub fn confirm_dab(c: &mut Classification, r: Option<&crate::dab::Report>) {
    let Some(r) = r else {
        if c.class == "ofdm_dab" {
            c.evidence.push(ev("dab_no_null", 0.0));
            c.class = "ofdm";
            c.family = "unknown";
            c.confidence = c.confidence.min(0.4);
        }
        return;
    };
    c.family = "broadcast";
    c.evidence.push(ev_d("dab_frames", r.frames as f32, format!("{:.0}", r.null_db)));
    if r.fibs_ok == 0 {
        c.class = "ofdm_dab";
        c.confidence = c.confidence.max(0.9);
        return;
    }
    c.class = "dab";
    c.confidence = 0.99;
    c.evidence.push(ev_d("dab_fibs", r.fibs_ok as f32, r.fibs.to_string()));
}

/// DVB-T2's P1 symbol: the C-A-B structure is nothing else's, and its S1/S2 say the preamble type and FFT size. The L1
/// signalling, when its CRC held, adds what the PLPs carry.
pub fn confirm_dvbt2(c: &mut Classification, r: &crate::dvbt2::Report) {
    // what the looks said about the OFDM symbol is superseded (a 32K symbol is too long for a short capture's
    // prefix correlation, which then latches onto something else)
    c.evidence.retain(|e| !e.key.starts_with("ofdm_"));
    c.class = "dvbt2";
    c.family = "tv";
    c.confidence = 0.99;
    let detail = [r.preamble.as_deref(), r.fft.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(", ");
    c.evidence.push(ev_d("dvbt2_p1", r.p1.len() as f32, detail));
    if let Some(ms) = r.frame_ms {
        c.evidence.push(ev("dvbt2_frame_ms", ms));
    }
    if let Some(l1) = &r.l1 {
        // the bit rates stay out: the app writes numbers in the reader's own way
        let plps = l1.plps.iter().map(|p| [p.modulation, p.code_rate].into_iter().flatten().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>();
        c.evidence.push(ev_d("dvbt2_l1", l1.plps.len() as f32, if plps.is_empty() { l1.guard.to_string() } else { plps.join(", ") }));
    }
    // PLP blocks whose LDPC and BCH checks held: the data itself came through
    if let Some(d) = r.data.as_ref().filter(|d| d.plps.iter().any(|p| p.good > 0)) {
        let (good, tried) = d.plps.iter().fold((0, 0), |(g, t), p| (g + p.good, t + p.blocks));
        c.evidence.push(ev_d("dvbt2_fec", good as f32, tried.to_string()));
    }
}

/// DVB-T's TPS: frames whose sync word and BCH check agree, and what they say about the multiplex.
pub fn confirm_dvbt(c: &mut Classification, r: &crate::dvbt::Report) {
    c.class = "dvbt";
    c.family = "tv";
    c.confidence = 0.99;
    // none counted: the radio's own demodulator read them
    let key = if r.frames > 0 { "dvbt_tps" } else { "dvbt_demodulator" };
    c.evidence.push(ev_d(key, r.frames as f32, format!("{}, {}, {}", r.mode, r.constellation, r.code_rate)));
    // transport stream packets whose RS check held: the data itself came through
    if let Some(d) = r.data.as_ref().filter(|d| d.packets > 0) {
        c.evidence.push(ev_d("dvbt_packets", d.packets as f32, (d.packets + d.bad_packets).to_string()));
    }
}

/// ISDB-T's TMCC: frames whose parity checks, and the layers they describe.
pub fn confirm_isdbt(c: &mut Classification, r: &crate::isdbt::Report) {
    c.evidence.retain(|e| !e.key.starts_with("ofdm_"));
    c.class = "isdbt";
    c.family = "tv";
    c.confidence = 0.99;
    let fft = ["2K", "4K", "8K"].get((r.mode as usize).saturating_sub(1)).copied().unwrap_or("?");
    c.evidence.push(ev_d("isdbt_tmcc", r.frames as f32, format!("{fft}, {}", r.guard)));
}

/// ATSC 1.0: field syncs a field apart and the pilot at the channel's lower edge. Nothing else repeats like that.
pub fn confirm_atsc(c: &mut Classification, r: &crate::atsc::Report) {
    c.evidence.retain(|e| !e.key.starts_with("ofdm_"));
    c.class = "atsc";
    c.family = "tv";
    c.confidence = 0.99;
    c.evidence.push(ev_d("atsc_fields", r.fields as f32, format!("{:.2}", r.sync_quality)));
    c.evidence.push(ev("atsc_pilot_db", r.pilot_db));
}

/// ATSC 3.0: bootstraps whose sequence matches a version of the standard, and L1-Basic when its CRC held.
pub fn confirm_atsc3(c: &mut Classification, r: &crate::atsc3::Report) {
    c.evidence.retain(|e| !e.key.starts_with("ofdm_"));
    c.class = "atsc3";
    c.family = "tv";
    c.confidence = 0.99;
    c.evidence.push(ev_d("atsc3_bootstrap", r.frames as f32, format!("{}.{}", r.major, r.minor)));
    if let Some(l1) = &r.l1 {
        c.evidence.push(ev_d("atsc3_l1", 1.0, format!("{}K, {}", l1.fft / 1024, l1.guard)));
    }
}

/// DTMB: headers that repeat within themselves (or from frame to frame) at the pace of its frames.
pub fn confirm_dtmb(c: &mut Classification, r: &crate::dtmb::Report) {
    c.evidence.retain(|e| !e.key.starts_with("ofdm_"));
    c.class = "dtmb";
    c.family = "tv";
    c.confidence = 0.99;
    c.evidence.push(ev_d("dtmb_frames", r.frames as f32, format!("PN{}", r.header)));
}

/// Wi-Fi beacons with a good FCS: the access points have named themselves. DSSS bursts without one still say
/// 802.11b (Barker chips are nothing else's).
pub fn confirm_wifi(c: &mut Classification, r: &crate::wifi::Report) {
    if r.networks.is_empty() && r.dsss < 2 && r.ofdm < 2 {
        return;
    }
    c.family = "wifi";
    if r.dsss > 0 {
        c.evidence.push(ev_d("wifi_dsss", r.dsss as f32, format!("{:.2}", r.seconds)));
    }
    if r.ofdm > 0 {
        c.evidence.push(ev_d("wifi_ofdm", r.ofdm as f32, format!("{:.2}", r.seconds)));
    }
    if r.networks.is_empty() {
        // packets with an 802.11 preamble, but no beacon caught: Wi-Fi all the same
        (c.class, c.confidence) = if r.dsss >= 2 { ("wifi_dsss", 0.85) } else { ("ofdm_wifi", c.confidence.max(0.85)) };
        return;
    }
    c.class = "wifi";
    c.confidence = 0.99;
    let names: Vec<&str> = r.networks.iter().map(|n| n.ssid.as_deref().unwrap_or("")).collect();
    c.evidence.push(ev_d("wifi_networks", r.networks.len() as f32, names.join("\u{1f}")));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::analyze;
    use crate::filter::cs8_to_complex;
    use crate::rds_synth::{SynthStation, synth_cs8};
    use rustfft::num_complex::Complex32;

    #[test]
    fn services_stay_where_they_exist() {
        let fm = |class: &'static str, evidence: Vec<Evidence>| Classification { class, family: "broadcast", confidence: 0.5, evidence };
        // a constant-envelope wide FM-looking signal at 1.88 GHz is not broadcast radio
        let mut c = fm("fm_broadcast_mono", vec![]);
        realistic(&mut c, 1880e6);
        assert_eq!(c.class, "fm_wide");
        // at 90 MHz it is
        let mut c = fm("fm_broadcast_mono", vec![]);
        realistic(&mut c, 90e6);
        assert_eq!(c.class, "fm_broadcast_mono");
        // decoded RDS far from the band: real content, probably a mirror image
        let mut c = fm("fm_broadcast", vec![ev("rds_groups", 12.0)]);
        realistic(&mut c, 3088e6);
        assert_eq!(c.class, "fm_broadcast");
        assert!(c.evidence.iter().any(|e| e.key == "image_suspect"));
    }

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
