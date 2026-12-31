//! What a transport stream carries besides picture and sound:
//!   cargo run --release --example tv_text -- multiplex.ts [dtmb]
//! `tv_live` makes a transport stream of a recording. Prints the programme guide.

use sdretriever_dsp::epg::Event;
use sdretriever_dsp::mpeg_ts::{Demux, PACKET};

/// Day, hour and minute in UTC.
fn when(e: &Event) -> String {
    let (days, m) = (e.at / 86_400, e.at / 60 % 1440);
    format!("day {days} {:02}:{:02} {:>4} min", m / 60, m % 60, e.for_s / 60)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let ts = std::fs::read(&a[0]).expect("a transport stream");
    let mut demux = if a.get(1).is_some_and(|s| s == "dtmb") { Demux::of_dtmb() } else { Demux::new() };
    for p in ts.chunks_exact(PACKET) {
        demux.push(p);
    }
    let s = demux.summary();
    println!("{} packets, {} errors, clock {:?}", s.packets, s.errors, s.utc);
    for v in &s.services {
        println!("{} {:?}: {:?}, now {:?}, next {:?}", v.id, v.name, v.streams, v.now, v.next);
    }
    for l in demux.guide.take() {
        println!("\n{:?}: {} events", l.channel, l.events.len());
        for e in &l.events {
            println!("  {} {}", when(e), e.title);
        }
    }
}
