//! What a transport stream carries besides picture and sound:
//!   cargo run --release --example tv_text -- multiplex.ts [dtmb]
//! `tv_live` makes a transport stream of a recording. Prints the programme guide, and of each programme its last pages of
//! teletext, when its subtitles come, and its closed captions.

use sdretriever_dsp::epg::Event;
use sdretriever_dsp::mpeg_ts::{Demux, PACKET};
use sdretriever_dsp::teletext::{Shown, COLS};
use sdretriever_dsp::tv::Video;
use sdretriever_dsp::tv_text::Texts;

/// Day, hour and minute in UTC.
fn when(e: &Event) -> String {
    let (days, m) = (e.at / 86_400, e.at / 60 % 1440);
    format!("day {days} {:02}:{:02} {:>4} min", m / 60, m % 60, e.for_s / 60)
}

/// A page's characters; its mosaics as blocks of three shades.
fn show(p: &Shown) {
    println!("--- {} ({}) links {:?} at {:?}", p.number, p.sub, p.links, p.at);
    for row in p.cells.chunks(COLS) {
        let line: String = row.iter().map(|c| match c & 0x1F_FFFF {
            c @ 0xE000..=0xE07F => [' ', '░', '▒', '█'][(c & 0x3F).count_ones().div_ceil(2) as usize],
            c => char::from_u32(c).unwrap_or('?'),
        }).collect();
        println!("  {}", line.trim_end());
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let ts = std::fs::read(&a[0]).expect("a transport stream");
    let new = || if a.get(1).is_some_and(|s| s == "dtmb") { Demux::of_dtmb() } else { Demux::new() };
    let mut demux = new();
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
    for v in &s.services {
        let Some((streams, _)) = demux.streams_of(v.id) else { continue };
        if let Some(&(kind, pid)) = streams.iter().find(|s| s.0 == "MPEG-2") {
            let mut one = new();
            one.pass(&[pid]);
            ts.chunks_exact(PACKET).for_each(|p| one.push(p));
            let mut texts = Texts::default();
            texts.captions.push(&Video::new(pid, kind).push(&one.take_passed()));
            println!("\n{} {:?}: captions {:?}", v.id, v.name, texts.all());
            texts.take_pages().iter().for_each(show);
        }
    }
    for v in &s.services {
        let mut texts = Texts::default();
        texts.set(demux.texts_of(v.id));
        if texts.list.is_empty() {
            continue;
        }
        println!("\n{} {:?}: {:?}", v.id, v.name, texts.list);
        let mut one = new();
        one.pass(&texts.pids().collect::<Vec<_>>());
        for p in ts.chunks_exact(PACKET) {
            one.push(p);
        }
        texts.push(&one.take_passed(), None);
        texts.take_pages().iter().for_each(show);
        for (text, c) in &texts.cues {
            let places: Vec<_> = c.areas.iter().map(|a| (a.x, a.y, a.width, a.height)).collect();
            println!("  {}: {:?} us on {:?}: {places:?}", texts.list[*text].language, c.at, c.screen);
        }
    }
}
