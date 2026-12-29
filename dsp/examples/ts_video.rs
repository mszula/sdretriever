//! Decodes the MPEG-2 or AVS video of a transport stream and writes its frames as raw 4:2:0, to compare with another
//! decoder's: `ts_video file.ts [pid] > out.yuv`. On the error output it says how many frames came and how fast.

use std::io::Write;

use sdretriever_dsp::mpeg_ts::{Demux, PACKET};
use sdretriever_dsp::{avs, mpeg2, tv};

fn main() {
    let mut args = std::env::args().skip(1);
    let ts = std::fs::read(args.next().expect("a file")).expect("readable");
    let mut demux = Demux::new();
    ts.chunks_exact(PACKET).for_each(|p| demux.push(p));
    let streams: Vec<(&str, u16)> = demux.summary().services.iter().filter_map(|s| demux.streams_of(s.id)).flat_map(|s| s.0).collect();
    eprintln!("{streams:?}");
    let video = |kind: &str| matches!(kind, "MPEG-2" | "AVS");
    let wanted: Option<u16> = args.next().and_then(|p| p.parse().ok());
    let Some(&(kind, pid)) = streams.iter().find(|s| video(s.0) && wanted.is_none_or(|p| p == s.1)) else { return };
    let mut pes = tv::Pes::default();
    let mut units = Vec::new();
    for p in ts.chunks_exact(PACKET).filter(|p| (p[1] as u16 & 0x1F) << 8 | p[2] as u16 == pid) {
        pes.push(p, &mut units);
    }
    let t = std::time::Instant::now();
    let mut shown = Vec::new();
    let pts = |u: &tv::PesPacket| u.pts.map(|t| t as i64 * 100 / 9);
    if kind == "AVS" {
        let mut dec = avs::Decoder::new();
        units.iter().for_each(|u| dec.push(&u.data, pts(u), &mut shown));
        dec.flush(&mut shown);
    } else {
        let mut dec = mpeg2::Decoder::new();
        units.iter().for_each(|u| dec.push(&u.data, pts(u), &mut shown));
        dec.flush(&mut shown);
    }
    let s = t.elapsed().as_secs_f64();
    eprintln!("{} units, {} frames in {:.0} ms: {:.0} a second", units.len(), shown.len(), s * 1e3, shown.len() as f64 / s);
    if let Some(f) = shown.first() {
        eprintln!("{} × {}, {}:{}, interlaced {}, top first {}, from {:?} µs", f.width, f.height, f.aspect.0, f.aspect.1, f.interlaced, f.top_first, f.pts_us);
    }
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for f in &shown {
        for (p, w, width, height) in [(&f.frame.y, f.frame.width, f.width, f.height), (&f.frame.u, f.frame.width / 2, f.width / 2, f.height / 2), (&f.frame.v, f.frame.width / 2, f.width / 2, f.height / 2)] {
            p.chunks_exact(w).take(height).for_each(|l| out.write_all(&l[..width]).expect("written"));
        }
    }
}
