//! Inmarsat Classic Aero from a cs8 recording around 1545 MHz: every P channel in it at once, wherever they are:
//!   cargo run --release --example aero -- capture.cs8 FC_MHz FS
use sdretriever_dsp::aero::Listener;
use sdretriever_dsp::filter::cs8_to_complex;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (fc, fs): (f64, f64) = (a[1].parse::<f64>().unwrap() * 1e6, a[2].parse().unwrap());
    let iq = cs8_to_complex(&std::fs::read(&a[0]).unwrap());
    let t = std::time::Instant::now();
    let mut l = Listener::new(fs, fc);
    // a quarter of a second at a time, as the radio worker gets it
    for c in iq.chunks((fs / 4.0) as usize) {
        l.push(c);
    }
    let s = &l.summary;
    println!("{:.1} s in {} ms: {} signal units, {} messages of other kinds than ACARS", l.seconds(), t.elapsed().as_millis(), l.units, s.others);
    println!("satellite: {}", s.satellite_deg.map_or("not known".to_string(), |d| format!("{:.1} degrees {}", d.abs(), if d < 0.0 { "west" } else { "east" })));
    for c in &s.on_air {
        println!("  {:.4} MHz, {:.0} bit/s, {:.1} dB, {} frames read, {} lost", c.hz / 1e6, c.bits_s, c.db, c.frames, c.lost);
    }
    for g in &s.stations {
        println!("station {:02X} {}: {:?} MHz", g.id, g.name.unwrap_or(""), g.channels_hz.iter().map(|h| h / 1e6).collect::<Vec<_>>());
    }
    for p in &s.aircraft {
        println!("aircraft {} {}: station {:02X}, {} messages", p.icao, p.reg.as_deref().unwrap_or("-"), p.station, p.messages);
    }
    for m in &s.messages {
        println!("{:7.2} s {:.4} MHz {} {} {}{}", m.t, m.channel_hz / 1e6, m.acars.reg, m.acars.label, m.acars.text, if m.acars.crc_ok { "" } else { " (damaged)" });
    }
}
