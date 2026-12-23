//! Mode S / ADS-B from a 2 MS/s cs8 recording:
//!   cargo run --release --example adsb -- capture.cs8
//! or a synthetic recording (three aircraft over real noise from another file, or Gaussian noise):
//!   cargo run --release --example adsb -- --synth out.cs8 SECONDS [noise.cs8]
use sdretriever_dsp::adsb::{Demodulator, FS, SynthAircraft, Tracker, synth_cs8};
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "--synth" {
        let secs: f64 = a[2].parse().unwrap();
        let fleet = [
            SynthAircraft { icao: 0x48AB12, callsign: "LOT3KM".into(), lat: 52.10, lon: 20.90, altitude_ft: 36000, speed_kt: 450.0, track_deg: 95.0, vertical_rate_fpm: 0, amplitude: 100.0, squawk: 0, category: (4, 3), selected_altitude_ft: 36000, qnh_hpa: 1013.6, nacp: 9, adsb_version: 2 },
            SynthAircraft { icao: 0x4CA7E2, callsign: "RYR82LA".into(), lat: 52.30, lon: 21.20, altitude_ft: 12000, speed_kt: 280.0, track_deg: 230.0, vertical_rate_fpm: -1536, amplitude: 50.0, squawk: 0, category: (4, 3), selected_altitude_ft: 12000, qnh_hpa: 1013.6, nacp: 8, adsb_version: 2 },
            SynthAircraft { icao: 0x3C6589, callsign: "DLH1626".into(), lat: 51.95, lon: 20.60, altitude_ft: 39000, speed_kt: 470.0, track_deg: 280.0, vertical_rate_fpm: 0, amplitude: 30.0, squawk: 0, category: (4, 5), selected_altitude_ft: 39000, qnh_hpa: 1013.6, nacp: 9, adsb_version: 2 },
        ];
        let mut out = synth_cs8(&fleet, 0.0, secs, 0.0, 7);
        match a.get(3) {
            Some(noise) => {
                let n = std::fs::read(noise).unwrap();
                for (o, v) in out.iter_mut().zip(n.iter().cycle()) {
                    *o = (*o as i8 as i16 + *v as i8 as i16).clamp(-128, 127) as i8 as u8;
                }
            }
            None => out = synth_cs8(&fleet, 0.0, secs, 4.0, 7),
        }
        std::fs::write(&a[1], out).unwrap();
        return;
    }
    let raw = std::fs::read(&a[0]).unwrap();
    let t = std::time::Instant::now();
    let mut d = Demodulator::new();
    let mut tr = Tracker::new();
    let (mut frames, mut ap) = (0usize, 0usize);
    for chunk in raw.chunks(2 * 1_000_000) {
        let (f, h) = d.push(&cs8_to_complex(chunk));
        frames += f.len();
        ap += h.len();
        tr.add(&f, &h, FS);
    }
    let (f, h) = d.push(&vec![Default::default(); 1000]);
    frames += f.len();
    tr.add(&f, &h, FS);
    let secs = raw.len() as f64 / 2.0 / FS;
    println!("{secs:.1} s, noise {:.2}, candidates {}, frames with a good CRC {frames}, address/parity tries {ap}, {} ms", d.noise * 128.0, d.candidates, t.elapsed().as_millis());
    let list = tr.aircraft(secs, f64::INFINITY);
    println!("aircraft: {}", list.len());
    for x in list {
        let pos = match (x.lat, x.lon) {
            (Some(la), Some(lo)) => format!("{la:.4}, {lo:.4} ({})", x.positions),
            _ => "-".into(),
        };
        println!(
            "{:8} {:30} {:9} {:>6} ft {:>6} GNSS {:>4} kt {:>4}° {:>6} ft/min  {}  AP {}  {:.1} dB  {:.1}-{:.1} s",
            x.icao,
            format!("{:?}", x.frames),
            x.callsign.as_deref().unwrap_or("-"),
            x.altitude_ft.map_or("-".into(), |v| v.to_string()),
            x.gnss_altitude_ft.map_or("-".into(), |v| v.to_string()),
            x.speed_kt.map_or("-".into(), |v| format!("{v:.0}")),
            x.track_deg.map_or("-".into(), |v| format!("{v:.0}")),
            x.vertical_rate_fpm.map_or("-".into(), |v| v.to_string()),
            pos,
            x.address_parity,
            x.level_db,
            x.first_s,
            x.last_s
        );
        // from replies to radars, for the most part
        let ft = |v: Option<i32>| v.map_or("-".into(), |v| format!("{v} ft"));
        let one = |v: Option<f32>, unit: &str| v.map_or("-".into(), |v| format!("{v:.1}{unit}"));
        println!(
            "         squawk {}  set to {} {} QNH {}  heading {}  IAS {}  TAS {}  Mach {}  roll {}  {}",
            x.squawk.as_deref().unwrap_or("-"),
            ft(x.selected_altitude_ft),
            one(x.selected_heading_deg, "°"),
            one(x.qnh_hpa, " hPa"),
            one(x.heading_deg, "°"),
            one(x.indicated_kt, " kt"),
            one(x.true_kt, " kt"),
            x.mach.map_or("-".into(), |v| format!("{v:.3}")),
            one(x.roll_deg, "°"),
            x.emergency.unwrap_or("")
        );
    }
}
