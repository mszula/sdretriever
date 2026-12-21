//! Runs the detector on a `hackrf_sweep -r` file and prints JSON to stdout.
//! An optional second file, recorded with the
//! antenna off at the same settings, is used as the radio's fingerprint (see `Detector::set_baseline`):
//!   cargo run --release --example csv -- sweeps.csv [no_antenna.csv]
use std::io::{BufRead, BufReader};

use sdretriever_dsp::detector::Detector;

struct Recording {
    start_hz: f64,
    bin_hz: f64,
    rows: Vec<Vec<f32>>,
}

fn read(path: &str) -> Recording {
    let file = BufReader::new(std::fs::File::open(path).expect("cannot open the file"));
    let (mut start_hz, mut bin_hz, mut width) = (0.0, 0.0, 0usize);
    let mut rows: Vec<Vec<f32>> = Vec::new();
    let mut current: Option<Vec<f32>> = None;
    let mut prev_lo: Option<f64> = None;
    for line in file.lines() {
        let line = line.unwrap();
        let p: Vec<&str> = line.split(',').map(str::trim).collect();
        if p.len() < 7 {
            continue;
        }
        let lo: f64 = p[2].parse().unwrap();
        if bin_hz == 0.0 {
            start_hz = lo;
            bin_hz = p[4].parse().unwrap();
            width = (7300e6 / bin_hz) as usize;
        }
        // a new sweep = hz_low jumps down
        if prev_lo.is_none_or(|x| lo < x - 500e6) {
            rows.extend(current.take());
            current = Some(vec![f32::NAN; width]);
        }
        prev_lo = Some(lo);
        let row = current.as_mut().unwrap();
        let i0 = ((lo - start_hz) / bin_hz).round() as usize;
        for (i, v) in p[6..].iter().enumerate() {
            if i0 + i < width {
                row[i0 + i] = v.parse().unwrap_or(f32::NAN);
            }
        }
    }
    // keep the last sweep only if it is complete
    if let (Some(last), Some(prev)) = (current, rows.last()) {
        let filled = |r: &Vec<f32>| r.iter().filter(|x| x.is_finite()).count();
        if filled(&last) as f64 >= 0.99 * filled(prev) as f64 {
            rows.push(last);
        }
    }
    let bins = rows.iter().filter_map(|r| r.iter().rposition(|x| x.is_finite())).max().map_or(0, |i| i + 1);
    for r in &mut rows {
        r.truncate(bins);
    }
    Recording { start_hz, bin_hz, rows }
}

fn detector(r: &Recording) -> Detector {
    let bins = r.rows.first().map_or(0, Vec::len);
    let mut d = Detector::new(bins, r.start_hz, r.bin_hz, r.rows.len());
    for row in &r.rows {
        d.push(row);
    }
    d
}

fn main() {
    let mut args = std::env::args().skip(1);
    let rec = read(&args.next().expect("pass a CSV file from hackrf_sweep"));
    let mut d = detector(&rec);
    if let Some(path) = args.next() {
        let base = read(&path);
        assert!(
            base.start_hz == rec.start_hz && (base.bin_hz - rec.bin_hz).abs() < 1e-3,
            "the fingerprint must use the same range and bin width"
        );
        d.set_baseline(&detector(&base).analyze().mean);
    }
    println!("{}", serde_json::to_string(&d.analyze().signals).unwrap());
}
