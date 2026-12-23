//! Watches a programme of a DVB-T2 multiplex in a recording as the app does live: the stream cut into T2-frames,
//! each decoded on its own (by a few threads), the transport streams joined in order, and the video's access units
//! written out as an HEVC (Annex B) file.
//!
//!     cargo run --release --example t2watch -- capture.cs8 [service index] [out.hevc] [threads]
//!
//! The capture is at 64/7 MHz (an 8 MHz channel's elementary rate), centred on the channel.

use sdretriever_dsp::dvbt2::FS_8MHZ;
use sdretriever_dsp::dvbt2_data::{Cut, Cutter, Frame, FrameDecoder, Streams, cs8_iq};
use sdretriever_dsp::tv::Video;
use std::io::Write;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cs8 = std::fs::read(&args[1]).expect("capture");
    let pick: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut out = args.get(3).map(|p| std::fs::File::create(p).expect("output"));
    let threads: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(4);
    let t0 = Instant::now();
    // the radio's transfers
    let mut cutter = Cutter::new(FS_8MHZ);
    let mut cuts: Vec<Cut> = Vec::new();
    for chunk in cs8.chunks(262_144) {
        cutter.push(chunk, &mut cuts);
    }
    let t_cut = t0.elapsed();
    // the workers, each with its own decoder, frames dealt in turn
    let t1 = Instant::now();
    let jobs: Vec<(usize, &Cut)> = cuts.iter().enumerate().collect();
    let mut frames: Vec<(usize, Option<Vec<u8>>)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|w| {
                let mine: Vec<(usize, &Cut)> = jobs.iter().filter(|(i, _)| i % threads == w).copied().collect();
                s.spawn(move || {
                    let mut dec = FrameDecoder::default();
                    mine.into_iter().map(|(i, c)| (i, dec.frame(&cs8_iq(&c.cs8), FS_8MHZ, &c.p1, c.at).map(|f| f.to_bytes()))).collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    frames.sort_by_key(|f| f.0);
    let t_dec = t1.elapsed();
    // joined in order
    let mut streams = Streams::default();
    let mut video: Option<Video> = None;
    let (mut units, mut keys, mut bytes) = (0, 0, 0);
    let mut first_key = false;
    for (_, f) in &frames {
        let f = f.as_deref().and_then(Frame::from_bytes);
        streams.push(f.as_ref());
        if video.is_none() {
            let d = streams.data();
            if let Some(s) = d.ts.services.get(pick) {
                if let Some((list, scrambled)) = streams.streams_of(s.id) {
                    if let Some(&(kind, pid)) = list.iter().find(|(k, _)| matches!(*k, "HEVC" | "H.264" | "MPEG-2")) {
                        println!("service {} ({}): {kind} on PID {pid:#x}{}, streams {list:?}", pick, s.id, if scrambled { ", scrambled" } else { "" });
                        streams.pass(&[pid]);
                        video = Some(Video::new(pid, kind));
                    }
                }
            }
        }
        if let Some(v) = &mut video {
            for u in v.push(&streams.take_passed()) {
                units += 1;
                keys += u.key as u32;
                first_key |= u.key;
                // a decoder starts at the first key frame
                if first_key || std::env::var("ALL").is_ok() {
                    bytes += u.data.len();
                    if let Some(o) = &mut out {
                        o.write_all(&u.data).unwrap();
                    }
                }
            }
        }
    }
    let d = streams.data();
    let seconds = cs8.len() as f64 / 2.0 / FS_8MHZ;
    println!(
        "{} frames cut in {:.0} ms, decoded in {:.0} ms on {threads} threads ({:.0} ms of signal); {}/{} decoded",
        cuts.len(),
        t_cut.as_secs_f64() * 1e3,
        t_dec.as_secs_f64() * 1e3,
        seconds * 1e3,
        frames.iter().filter(|f| f.1.is_some()).count(),
        frames.len()
    );
    for p in &d.plps {
        println!("PLP {}: {}/{} blocks, {} packets, {} bad", p.id, p.good, p.blocks, p.packets, p.bad_packets);
    }
    println!("{} services, TS errors {}", d.ts.services.len(), d.ts.errors);
    if let Some(v) = &video {
        println!("video: {units} access units, {keys} key, {bytes} bytes from the first key on, codec {:?}", v.codec);
    }
}
