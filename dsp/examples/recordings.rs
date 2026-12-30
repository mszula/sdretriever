//! Runs every recording in a folder through the app's recognition and compares what it read with the last accepted run,
//! so that a change to one decoder shows what it did to all the others:
//!   cargo run --release --example recordings                  compare (the first run accepts everything)
//!   cargo run --release --example recordings -- 2427 dab_     only the files whose path has one of these in it
//!   cargo run --release --example recordings -- --accept      take what it reads now as right
//! With --show it prints what each recording holds, with --all also the measurements that moved, with --find it looks
//! for the signals in the recordings again, and --dir DIR takes another folder than ../skany. It ends with 1 when
//! something differs.
//!
//! The folder holds .cs8 files and the app's .sigmf archives, at any depth. A .cs8 is named as the app dumps them,
//! 433920kHz_2280000sps_NAME.cs8, or has a line in a recordings.txt beside it: "NAME fc=433920000 fs=2280000". The
//! accepted results go to accepted.json in the same folder. They hold what the recordings say (names, cells, addresses),
//! so they belong where the recordings are: out of the repository.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use sdretriever_dsp::classify::by_features;
use sdretriever_dsp::detector::Detector;
use sdretriever_dsp::filter::cs8_to_complex;
use sdretriever_dsp::rtl_sweep::RtlSweep;
use sdretriever_dsp::wasm::Identifier;
use sdretriever_dsp::{ais, aprs, dsc, gnss, hfdl, uat, wmbus};
use serde_json::{Map, Value, json};

/// Samples in one go: the app never records more at once than about this, and a longer file is cut into pieces.
const PIECE: usize = 10_000_000;
/// What a piece takes of the next one, so that a packet on the seam is whole in one of them: this many seconds (a LoRa
/// packet at SF11 lasts most of one), but no more than so many samples.
const OVERLAP_S: f64 = 1.0;
const MAX_OVERLAP: usize = PIECE / 3;
/// As the app has them (`NARROW_MAX_HZ` and `NARROW_MIN_HZ` in store.ts): what counts as a narrow signal, and how wide
/// a target it gets at least.
const NARROW_MAX_HZ: f64 = 1.2e6;
const NARROW_MIN_HZ: f64 = 250e3;
/// Signals looked at in one recording at most, the strongest first.
const MAX_FOUND: usize = 16;

struct Recording {
    /// Its path from the folder: the key in accepted.json.
    name: String,
    path: PathBuf,
    center_hz: f64,
    fs: f64,
}

/// Where in a recording to look: the frequency and the width, Hz.
type Target = (f64, f64);
/// What was read of one target, as "path in the result" → value.
type Facts = BTreeMap<String, Value>;

/// One recording's results, target by target and piece by piece ("433.920 MHz", "433.920 MHz, piece 2").
#[derive(Clone, Default)]
struct Outcome {
    targets: Vec<Target>,
    read: BTreeMap<String, Facts>,
    ms: u64,
}

// ---------- the recordings ----------

/// "NAME fc=HZ fs=HZ" lines; whatever else stands in a line is somebody's note.
fn listed(dir: &Path) -> BTreeMap<String, (f64, f64)> {
    let text = std::fs::read_to_string(dir.join("recordings.txt")).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let value = |key: &str| l.split_whitespace().find_map(|w| w.strip_prefix(key)?.parse::<f64>().ok());
            Some((l.split_whitespace().next()?.to_string(), (value("fc=")?, value("fs=")?)))
        })
        .collect()
}

/// The centre and the rate in a name the app gave: 433920kHz_2280000sps_NAME.cs8.
fn from_name(stem: &str) -> Option<(f64, f64)> {
    let mut parts = stem.split('_');
    let khz: f64 = parts.next()?.strip_suffix("kHz")?.parse().ok()?;
    let fs: f64 = parts.next()?.strip_suffix("sps")?.parse().ok()?;
    Some((khz * 1e3, fs))
}

/// The file ending with `suffix` in a tar archive.
fn in_tar<'a>(tar: &'a [u8], suffix: &str) -> Option<&'a [u8]> {
    let mut at = 0;
    while at + 512 <= tar.len() && tar[at] != 0 {
        let text = |a: usize, b: usize| String::from_utf8_lossy(&tar[at + a..at + b]).trim_matches(['\0', ' ']).to_string();
        let size = usize::from_str_radix(&text(124, 136), 8).ok()?;
        if text(0, 100).ends_with(suffix) {
            return tar.get(at + 512..at + 512 + size);
        }
        at += 512 + size.div_ceil(512) * 512;
    }
    None
}

fn find_recordings(root: &Path, dir: &Path, out: &mut Vec<Recording>, unknown: &mut Vec<String>) {
    let list = listed(dir);
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            find_recordings(root, &path, out, unknown);
            continue;
        }
        let name = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let about = match path.extension().and_then(|e| e.to_str()) {
            Some("cs8") => list.get(&stem).copied().or_else(|| from_name(&stem)),
            Some("sigmf") => std::fs::read(&path).ok().and_then(|tar| {
                let meta: Value = serde_json::from_slice(in_tar(&tar, ".sigmf-meta")?).ok()?;
                (meta["global"]["core:datatype"] == "ci8").then_some(())?;
                Some((meta["captures"][0]["core:frequency"].as_f64()?, meta["global"]["core:sample_rate"].as_f64()?))
            }),
            _ => continue,
        };
        match about {
            Some((center_hz, fs)) => out.push(Recording { name, path, center_hz, fs }),
            None => unknown.push(name),
        }
    }
}

fn samples(r: &Recording) -> Vec<u8> {
    let mut raw = std::fs::read(&r.path).unwrap_or_default();
    if r.path.extension().is_some_and(|e| e == "sigmf") {
        raw = in_tar(&raw, ".sigmf-data").unwrap_or_default().to_vec();
    }
    raw.truncate(raw.len() / 2 * 2);
    raw
}

// ---------- where to look ----------

/// The signals in a recording: the app's detector on its spectrum, or the middle where the app would have centred the
/// recording on a channel. Known packet channels are looked at whether or not something stands out there: weak packets
/// do not, and it is worth knowing that a decoder keeps silent on noise.
fn targets(r: &Recording, cs8: &[u8]) -> Vec<Target> {
    let near = |rate: f64| (r.fs - rate).abs() < 10.0;
    // a TV channel at 8/7 of its width, a DAB block, a GSM carrier, a navaid narrowed in the worker
    if let Some(w) = [6e6, 7e6, 8e6].into_iter().find(|w| near(w * 8.0 / 7.0) && (45e6..900e6).contains(&r.center_hz)) {
        return vec![(r.center_hz, w * 0.95)];
    }
    if near(2.048e6) {
        return vec![(r.center_hz, 1.536e6)];
    }
    if near(13e6 / 6.0) || r.fs < 300e3 {
        return vec![(r.center_hz, NARROW_MIN_HZ)];
    }
    let bin_hz = if r.fs > 6e6 { 50e3 } else { 20e3 };
    let usable = 0.8 * r.fs;
    let lo = r.center_hz - usable / 2.0;
    let n_fft = ((r.fs / bin_hz * 4.0) as usize).next_power_of_two();
    // The detector takes the quietest tenth of the 50 MHz around a bin as noise, and past the ends of its range repeats
    // the first and the last bin. A recording is narrower than that, so its two ends would decide. With nothing
    // received around it, which the detector leaves out, the noise comes from the recording itself.
    const AROUND_HZ: f64 = 30e6;
    let mut sweep = RtlSweep::new(lo - AROUND_HZ, lo + usable + AROUND_HZ, bin_hz, n_fft);
    // like sweeps some milliseconds apart: enough of them to tell bursts from what is always on
    const ROWS: usize = 100;
    let mut detector = Detector::new(sweep.bins(), sweep.start_hz(), sweep.bin_hz(), ROWS);
    for row in cs8.chunks((cs8.len() / ROWS / 2 * 2).max(2 * n_fft)).take(ROWS) {
        let take = row.len().min(2 * n_fft * 64);
        // the sweep takes a stick's unsigned bytes
        let cu8: Vec<u8> = row[..take].iter().map(|&b| b ^ 0x80).collect();
        sweep.push(&cu8, r.center_hz, r.fs);
        detector.push(&sweep.take_row());
    }
    let mut found: Vec<Target> = Vec::new();
    for s in detector.analyze().signals {
        let width = s.freq_hi - s.freq_lo;
        let narrow = width <= NARROW_MAX_HZ;
        let t = if narrow { (s.freq, width.max(NARROW_MIN_HZ)) } else { ((s.freq_lo + s.freq_hi) / 2.0, width) };
        // pieces of one signal, closer than a channel of broadcast FM
        if found.len() < MAX_FOUND && !found.iter().any(|f| (f.0 - t.0).abs() < 100e3) {
            found.push(t);
        }
    }
    // a carrier that fills the recording has no floor beside it to stand out of
    if r.fs >= 8e6 {
        found.push((r.center_hz, 0.75 * r.fs));
    }
    let channels: [Target; 11] = [
        (ais::CHANNELS_HZ[0], 25e3),
        (ais::CHANNELS_HZ[1], 25e3),
        (aprs::FREQ_HZ, 25e3),
        (dsc::CHANNEL_HZ, 25e3),
        (136.975e6, 25e3),
        (uat::CHANNEL_HZ, 1.3e6),
        (wmbus::CHANNEL_HZ, 300e3),
        (gnss::L1_HZ, 2e6),
        (gnss::B1I_HZ, 2e6),
        (gnss::G1_HZ - 281_250.0, 8.4e6),
        (1090e6, 2e6),
    ];
    for (hz, w) in channels {
        let w = w.max(NARROW_MIN_HZ);
        if (hz - r.center_hz).abs() + w / 2.0 <= r.fs * 0.5 && !found.iter().any(|f| (f.0 - hz).abs() < 20e3) {
            found.push((hz, w));
        }
    }
    found.iter().map(|&(hz, w)| (hz.round(), w.round())).collect()
}

// ---------- recognition ----------

/// Fields that tell which one an object in a list is, so that a new neighbour does not shift the rest.
const NAMES: [&str; 21] = [
    "key", "bssid", "icao", "address", "mmsi", "callsign", "call", "home", "pan", "sid", "prn", "rfpi", "lap", "number",
    "serial", "ssid", "pci", "id", "code", "channel", "freq_hz",
];

/// The result as flat facts. Empty and missing values stay out; numbers are cut to what a decoder can mean.
fn flatten(at: &str, v: &Value, out: &mut Facts) {
    let join = |k: &str| if at.is_empty() { k.to_string() } else { format!("{at}.{k}") };
    match v {
        Value::Null => {}
        Value::Object(o) => o.iter().for_each(|(k, v)| flatten(&join(k), v, out)),
        Value::Array(a) if a.iter().any(Value::is_object) => {
            let mut seen: BTreeMap<String, usize> = BTreeMap::new();
            for x in a {
                let name = NAMES.iter().find_map(|k| match &x[*k] {
                    Value::String(s) if !s.is_empty() => Some(s.clone()),
                    Value::Number(n) if *k == "freq_hz" => n.as_f64().map(|f| format!("{:.2} MHz", f / 1e6)),
                    Value::Number(n) => Some(format!("{k} {n}")),
                    _ => None,
                });
                let name = name.unwrap_or_default();
                let nth = seen.entry(name.clone()).and_modify(|n| *n += 1).or_insert(1);
                let label = match (name.as_str(), *nth) {
                    ("", n) => format!("[{n}]"),
                    (_, 1) => format!("[{name}]"),
                    (_, n) => format!("[{name} #{n}]"),
                };
                flatten(&format!("{at}{label}"), x, out);
            }
        }
        Value::Array(a) if a.is_empty() => {}
        Value::Array(a) => {
            out.insert(at.to_string(), a.iter().map(rounded).collect());
        }
        _ => {
            out.insert(at.to_string(), rounded(v));
        }
    }
}

/// Four places after the point: what is left of a measurement after them is noise, and does not survive JSON.
fn rounded(v: &Value) -> Value {
    match v.as_f64().filter(|_| v.is_f64()) {
        Some(f) => json!((f * 1e4).round() / 1e4),
        None => v.clone(),
    }
}

fn recognise(r: &Recording, known: Option<&[Target]>) -> Outcome {
    let cs8 = samples(r);
    let t0 = Instant::now();
    let targets = known.map(<[Target]>::to_vec).unwrap_or_else(|| targets(r, &cs8));
    let offsets: Vec<f64> = targets.iter().map(|t| t.0 - r.center_hz).collect();
    let widths: Vec<f64> = targets.iter().map(|t| t.1).collect();
    let keys: Vec<String> = targets.iter().map(|t| format!("{:.3} MHz", t.0 / 1e6)).collect();
    // one for the whole recording, as the app has one for a radio: RDS fills in from piece to piece
    let mut identifier = Identifier::new();
    let mut read = BTreeMap::new();
    let pieces = (cs8.len() / 2).div_ceil(PIECE).max(1);
    let step = (cs8.len() / 2).div_ceil(pieces) * 2;
    let overlap = ((OVERLAP_S * r.fs) as usize).min(MAX_OVERLAP) * 2;
    for (i, from) in (0..cs8.len()).step_by(step.max(2)).enumerate() {
        let piece = &cs8[from..(from + step + overlap).min(cs8.len())];
        let results = identifier.recognise(piece, r.fs, r.center_hz, &offsets, &widths, keys.clone());
        for (key, result) in keys.iter().zip(results) {
            let mut value = serde_json::to_value(result).expect("results are plain data");
            value.as_object_mut().map(|o| o.remove("key"));
            let mut facts = Facts::new();
            flatten("", &value, &mut facts);
            read.insert(if pieces > 1 { format!("{key}, piece {}", i + 1) } else { key.clone() }, facts);
        }
    }
    // the app reads APRS by following the channel, not from a capture
    if (aprs::FREQ_HZ - r.center_hz).abs() < r.fs / 2.0 - 10e3 {
        let mut l = aprs::Listener::new(r.fs, aprs::FREQ_HZ - r.center_hz);
        cs8.chunks(1 << 19).for_each(|c| {
            l.push(&cs8_to_complex(c));
        });
        let mut facts = Facts::from([("packets".to_string(), json!(l.stations.packets))]);
        for s in &l.stations.list {
            let station = serde_json::to_value(s).expect("results are plain data");
            flatten(&format!("[{}]", s.call), &station, &mut facts);
        }
        read.insert("APRS, followed".into(), facts);
    }
    // nor HFDL, whose bursts are longer than most captures
    let mut l = hfdl::Listener::new(r.fs, r.center_hz);
    if l.covers() {
        cs8.chunks(1 << 19).for_each(|c| {
            l.push(&cs8_to_complex(c));
        });
        if l.summary.bursts + l.summary.lost > 0 {
            let mut facts = Facts::new();
            flatten("", &serde_json::to_value(&l.summary).expect("results are plain data"), &mut facts);
            read.insert("HFDL, followed".into(), facts);
        }
    }
    Outcome { targets, read, ms: t0.elapsed().as_millis() as u64 }
}

// ---------- the accepted run ----------

fn to_json(o: &Outcome) -> Value {
    let read: Map<String, Value> =
        o.read.iter().map(|(k, f)| (k.clone(), Value::Object(f.clone().into_iter().collect()))).collect();
    json!({ "targets": o.targets, "ms": o.ms, "read": read })
}

fn from_json(v: &Value) -> Option<Outcome> {
    let targets = v["targets"].as_array()?.iter().map(|t| Some((t[0].as_f64()?, t[1].as_f64()?))).collect::<Option<_>>()?;
    let read = v["read"].as_object()?.iter();
    let read = read.map(|(k, f)| Some((k.clone(), f.as_object()?.clone().into_iter().collect()))).collect::<Option<_>>()?;
    Some(Outcome { targets, read, ms: v["ms"].as_u64()? })
}

// ---------- the comparison ----------

fn class(f: &Facts) -> &str {
    f.get("classification.class").and_then(Value::as_str).unwrap_or("")
}

/// Whether two measurements say the same thing: frequencies to 1 ppm, the rest to a twentieth or two tenths.
fn close(a: f64, b: f64) -> bool {
    let d = (a - b).abs();
    if a.abs() > 1e6 { d <= a.abs() * 1e-6 } else { d <= (a.abs() * 0.05).max(0.2) }
}

/// Measured on the way, not what a signal says: they move with every change to a filter.
fn is_measurement(path: &str) -> bool {
    path.starts_with("features.") || path.starts_with("classification.evidence") || matches!(path, "classification.confidence" | "stands_db")
}

#[derive(Default)]
struct Diff {
    lost: usize,
    gained: usize,
    changed: usize,
    measured: usize,
    lines: Vec<String>,
}

fn compare(old: &Outcome, new: &Outcome, all: bool) -> Diff {
    let mut d = Diff::default();
    let none = Facts::new();
    for key in old.read.keys().chain(new.read.keys()).collect::<BTreeSet<_>>() {
        let (a, b) = (old.read.get(key).unwrap_or(&none), new.read.get(key).unwrap_or(&none));
        let (was, is) = (class(a), class(b));
        let mut lines = Vec::new();
        let mut verdict = "";
        if was != is {
            // named by a decoder (or by a shape of its own, as LTE's symbol is) against only described
            verdict = match (by_features(was) || was.is_empty(), by_features(is) || is.is_empty()) {
                (false, true) => "LOST",
                (true, false) => "gained",
                _ => "changed",
            };
        }
        for path in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
            let line = match (a.get(path), b.get(path)) {
                (Some(x), Some(y)) if x == y => continue,
                (Some(x), Some(y)) => {
                    let floats = x.is_f64() && y.is_f64();
                    if floats && close(x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)) {
                        d.measured += 1;
                        continue;
                    }
                    format!("{path}: {x} → {y}")
                }
                (Some(x), None) => format!("- {path}: {x}"),
                (None, Some(y)) => format!("+ {path}: {y}"),
                (None, None) => continue,
            };
            if is_measurement(path) {
                d.measured += 1;
                if !all {
                    continue;
                }
            } else if verdict.is_empty() {
                verdict = "changed";
            }
            lines.push(format!("      {line}"));
        }
        match verdict {
            "LOST" => d.lost += 1,
            "gained" => d.gained += 1,
            "changed" => d.changed += 1,
            _ if lines.is_empty() => continue,
            _ => {}
        }
        let word = |c: &str| if c.is_empty() { "nothing".to_string() } else { c.to_string() };
        let name = if was == is { is.to_string() } else { format!("{} → {}", word(was), word(is)) };
        d.lines.push(format!("  {key}  {name}  {verdict}"));
        d.lines.extend(lines);
    }
    d
}

fn show(o: &Outcome) {
    for (key, f) in &o.read {
        println!("  {key}  {}", class(f));
        for (path, v) in f.iter().filter(|(p, _)| !is_measurement(p) && !p.starts_with("classification.")) {
            println!("      {path}: {v}");
        }
    }
}

fn main() {
    let mut dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../skany"));
    let (mut accept, mut shown, mut all, mut find) = (false, false, false, false);
    let mut only: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--accept" => accept = true,
            "--show" => shown = true,
            "--all" => all = true,
            "--find" => find = true,
            "--dir" => dir = PathBuf::from(args.next().expect("--dir needs a folder")),
            _ if a.starts_with("--") => panic!("no such option: {a}"),
            _ => only.push(a),
        }
    }
    let (mut recordings, mut unknown) = (Vec::new(), Vec::new());
    find_recordings(&dir, &dir, &mut recordings, &mut unknown);
    recordings.retain(|r| only.is_empty() || only.iter().any(|o| r.name.contains(o.as_str())));
    if recordings.is_empty() {
        eprintln!("no recordings in {}", dir.display());
        std::process::exit(2);
    }
    let file = dir.join("accepted.json");
    let mut accepted: BTreeMap<String, Value> = match std::fs::read(&file) {
        Ok(text) => serde_json::from_slice(&text).expect("accepted.json is damaged"),
        Err(_) => BTreeMap::new(),
    };
    let old: BTreeMap<String, Outcome> = accepted.iter().filter_map(|(k, v)| Some((k.clone(), from_json(v)?))).collect();

    // the longest first, so that none of them is left for the end alone
    let size = |r: &Recording| std::fs::metadata(&r.path).map_or(0, |m| m.len() / 10_000);
    recordings.sort_by_key(|r| std::cmp::Reverse(old.get(&r.name).map_or_else(|| size(r), |o| o.ms)));

    let t0 = Instant::now();
    let next = AtomicUsize::new(0);
    let done: Mutex<BTreeMap<String, Option<Outcome>>> = Mutex::new(BTreeMap::new());
    std::thread::scope(|s| {
        // one core stays free for whatever else the computer is doing
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get().max(2) - 1) {
            s.spawn(|| {
                while let Some(r) = recordings.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let known = old.get(&r.name).filter(|_| !find).map(|o| o.targets.as_slice());
                    // a decoder that panics on one recording is a finding, not the end of the run
                    let out = std::panic::catch_unwind(|| recognise(r, known)).ok();
                    let mut done = done.lock().unwrap();
                    done.insert(r.name.clone(), out);
                    eprint!("\r{} of {}", done.len(), recordings.len());
                }
            });
        }
    });
    eprintln!("\r{} recordings in {:.0} s", recordings.len(), t0.elapsed().as_secs_f64());

    let mut sum = Diff::default();
    let (mut fresh, mut crashed) = (0, 0);
    let done = done.into_inner().unwrap();
    for (name, out) in &done {
        let Some(out) = out else {
            println!("{name}\n  CRASHED");
            crashed += 1;
            continue;
        };
        if shown {
            println!("{name}  ({} ms)", out.ms);
            show(out);
        }
        match old.get(name) {
            Some(o) => {
                let d = compare(o, out, all);
                if !d.lines.is_empty() {
                    println!("{name}\n{}", d.lines.join("\n"));
                }
                // several run at once, so only a big difference means anything
                if out.ms > 2 * o.ms + 2_000 {
                    println!("{name}\n  slower: {:.1} s → {:.1} s", o.ms as f64 / 1e3, out.ms as f64 / 1e3);
                }
                sum.lost += d.lost;
                sum.gained += d.gained;
                sum.changed += d.changed;
                sum.measured += d.measured;
            }
            None => fresh += 1,
        }
        if accept || !old.contains_key(name) {
            accepted.insert(name.clone(), to_json(out));
        }
    }
    let missing: Vec<&String> = old.keys().filter(|k| only.is_empty() && !done.contains_key(*k)).collect();
    for name in &missing {
        println!("{name}\n  no longer in the folder");
        if accept {
            accepted.remove(*name);
        }
    }
    for name in &unknown {
        println!("{name}\n  skipped: neither its name nor recordings.txt says where and how fast it was recorded");
    }
    println!(
        "lost {}, gained {}, changed {}, crashed {crashed}; measurements that moved: {}; new recordings: {fresh}",
        sum.lost, sum.gained, sum.changed, sum.measured
    );
    if accept || fresh > 0 {
        std::fs::write(&file, serde_json::to_vec_pretty(&accepted).unwrap()).expect("cannot write accepted.json");
        println!("{} {}", if accept { "accepted in" } else { "the new ones added to" }, file.display());
    }
    if !accept && sum.lost + sum.gained + sum.changed + crashed > 0 {
        std::process::exit(1);
    }
}
