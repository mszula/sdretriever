//! Puts a transport stream on the air as DVB-T, for the live chain to receive:
//!   cargo run --release --example tv_synth -- in.ts seconds > out.cs8
//! 8K, 64-QAM, rate 2/3, guard 1/4 in 8 MHz: the stream has to have 19 905 882 bit/s (ffmpeg's -muxrate). The output is at
//! 64/7 MS/s, with noise and a frequency error.

use std::io::Write;

use sdretriever_dsp::dvbt::synth::{Live, Params};
use sdretriever_dsp::mpeg_ts::synth::Mux;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let ts = std::fs::read(&a[0]).expect("a transport stream");
    let samples = (a[1].parse::<f64>().expect("seconds") * 64e6 / 7.0) as usize;
    let p = Params { mode: 1, constellation: 2, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 3, cell_id: None };
    let mut live = Live::new(&p, Mux::replay(ts), 2_300.0, 0.04, 1);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let t = std::time::Instant::now();
    for _ in 0..samples / 65_536 {
        out.write_all(&live.next(65_536)).expect("written");
    }
    eprintln!("{} s", t.elapsed().as_secs_f64());
}
