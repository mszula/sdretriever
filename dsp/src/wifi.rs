//! Wi-Fi access points from their beacons. 802.11b DSSS at 1 and 2 Mb/s: the 11-chip Barker code at 11 Mchip/s,
//! DBPSK (1 Mb/s) or DQPSK (2 Mb/s), the self-synchronising scrambler x^7 + x^4 + 1, a long PLCP preamble with a
//! CRC-16 header, and the MAC frame's CRC-32. Most 2.4 GHz access points still send their beacons this way (the
//! lowest basic rate); the beacon then gives the network's name, BSSID, channel, security and standards.
//!
//! At 20 MS/s one 1 µs symbol is exactly 20 samples, so the Barker matched filter is a 20-tap template and symbol
//! timing is a whole sample: no resampling.

use std::collections::BTreeMap;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::fm::Mixer;

/// The rate the decoder works at; other rates are not supported (the app captures Wi-Fi at 20 MS/s).
pub const FS: f64 = 20e6;
const SPS: usize = 20;
const BARKER: [f32; 11] = [1., -1., 1., 1., -1., 1., 1., 1., -1., -1., -1.];
/// Long preamble: 128 scrambled ones, then this start-of-frame delimiter (sent least significant bit first).
const SFD_LONG: u16 = 0xF3A0;
/// A beacon at 1 Mb/s lasts at least the 192 µs preamble and header plus ~50 bytes.
const MIN_BURST_US: usize = 400;

fn template() -> [f32; SPS] {
    core::array::from_fn(|n| BARKER[((n as f64 + 0.5) * 11.0 / SPS as f64) as usize])
}

/// One frame with a good FCS.
#[derive(Clone, Debug)]
pub struct Frame {
    pub bytes: Vec<u8>,
    pub rate_mbps: f32,
    /// Mean power of the burst, dB full scale.
    pub level_db: f32,
    /// Start in the capture, µs.
    pub at_us: f64,
}

/// An access point as its beacons describe it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Network {
    pub bssid: String,
    /// None: a hidden network (empty or zeroed SSID).
    pub ssid: Option<String>,
    /// From the DS parameter set.
    pub channel: Option<u8>,
    /// "open", "wep", "wpa", "wpa2", "wpa3", "wpa2/wpa3", "wpa2-enterprise", "wpa3-enterprise", "owe".
    pub security: String,
    /// "b", "g", "n", "ac", "ax", "be" as the beacon advertises them.
    pub standards: Vec<String>,
    pub interval_tu: u16,
    /// Country code from the country element ("PL").
    pub country: Option<String>,
    pub beacons: u32,
    pub level_db: f32,
    /// The BSSID is locally administered: a virtual interface (guest network, mesh, a phone's hotspot).
    pub local: bool,
    /// Channel width the access point uses (20, 40, 80, 160 MHz), from its HT/VHT operation elements.
    pub width_mhz: u16,
    /// Remote ID: this is a drone, not a network.
    pub drone: Option<crate::remote_id::Drone>,
}

/// What a capture of a Wi-Fi channel showed.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Bursts that looked like DSSS (Barker correlation).
    pub dsss: u32,
    /// Bursts that started with OFDM's short training field (802.11a/g/n/ac/ax all do).
    pub ofdm: u32,
    /// Frames with a good FCS, of any kind.
    pub frames: u32,
    pub networks: Vec<Network>,
    pub seconds: f32,
    /// Of the OFDM frames.
    #[serde(skip)]
    pub constellation: Option<crate::constellation::Constellation>,
}

// ---------- checks ----------

/// CCITT CRC-16 of the PLCP header, bits in transmit order; the result as transmitted (x^15 first, complemented).
fn header_crc(bits: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in bits {
        let fb = ((crc >> 15) as u8 ^ b) & 1;
        crc <<= 1;
        if fb == 1 {
            crc ^= 0x1021;
        }
    }
    !crc
}

/// IEEE 802.3 CRC-32 (the MAC frame's FCS).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn bits_lsb(value: u32, n: usize) -> impl Iterator<Item = u8> {
    (0..n).map(move |i| (value >> i & 1) as u8)
}

fn value_lsb(bits: &[u8]) -> u32 {
    bits.iter().enumerate().fold(0, |v, (i, &b)| v | (b as u32) << i)
}

fn descramble(raw: &[u8]) -> Vec<u8> {
    (0..raw.len()).map(|k| raw[k] ^ if k >= 7 { raw[k - 4] ^ raw[k - 7] } else { 0 }).collect()
}

// ---------- receiver ----------

/// Stretches of the capture (20 MS/s) standing over the noise floor for at least `min_us`, as sample ranges.
pub(crate) fn bursts(x: &[Complex32], min_us: usize) -> Vec<(usize, usize)> {
    let blocks: Vec<f32> = x.chunks_exact(SPS).map(|b| b.iter().map(|v| v.norm_sqr()).sum::<f32>()).collect();
    if blocks.len() < min_us {
        return Vec::new();
    }
    let mut sorted = blocks.clone();
    sorted.sort_by(f32::total_cmp);
    // the quietest fifth is noise even on a busy channel
    let thr = sorted[sorted.len() / 5].max(1e-12) * 2.0;
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut quiet = 0;
    for (i, &p) in blocks.iter().enumerate() {
        if p > thr {
            start.get_or_insert(i);
            quiet = 0;
        } else if let Some(s) = start {
            quiet += 1;
            // a dip of a few µs (Barker sidelobes, fading) does not end the burst
            if quiet > 3 {
                let end = i - quiet + 1;
                if end - s >= min_us {
                    out.push((s.saturating_sub(2) * SPS, (end + 2).min(blocks.len()) * SPS));
                }
                start = None;
                quiet = 0;
            }
        }
    }
    if let Some(s) = start {
        let end = blocks.len() - quiet;
        if end - s >= min_us {
            out.push((s.saturating_sub(2) * SPS, blocks.len() * SPS));
        }
    }
    out
}

/// Barker correlations, one per symbol, following the symbol clock (the access point's crystal and ours differ
/// by tens of ppm: a 2 ms frame drifts by a couple of samples).
fn symbols(x: &[Complex32], tmpl: &[f32; SPS]) -> Option<Vec<Complex32>> {
    let corr = |i: usize| -> Complex32 { x[i..i + SPS].iter().zip(tmpl).map(|(v, t)| v * *t).sum() };
    let n = x.len().checked_sub(SPS + 1)? / SPS;
    if n < 200 {
        return None;
    }
    let mut energy = [0f32; SPS];
    for k in 1..n.min(300) {
        for (p, e) in energy.iter_mut().enumerate() {
            *e += corr(k * SPS + p).norm();
        }
    }
    let (best, peak) = energy.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let mean = energy.iter().sum::<f32>() / SPS as f32;
    // DSSS has one sharp correlation peak per symbol; OFDM and noise spread evenly over the phases
    if *peak < 1.6 * mean {
        return None;
    }
    let mut pos = SPS + best;
    let (mut early, mut late, mut on) = (0f32, 0f32, 0f32);
    let mut out = Vec::with_capacity(n);
    while pos + SPS + 1 < x.len() {
        let c = corr(pos);
        let (e, l) = (corr(pos - 1).norm(), corr(pos + 1).norm());
        let k = 0.05;
        early += k * (e - early);
        late += k * (l - late);
        on += k * (c.norm() - on);
        out.push(c);
        pos += SPS;
        // let the averages settle before trusting them
        if out.len() < 16 {
            continue;
        }
        if late > on * 1.03 {
            pos += 1;
            (early, late) = (on, on);
        } else if early > on * 1.03 {
            pos -= 1;
            (early, late) = (on, on);
        }
    }
    Some(out)
}

/// Phase steps between symbols with the carrier offset taken out (estimated on the squared steps, which
/// removes DBPSK's 0/π).
fn steps(sym: &[Complex32]) -> Vec<Complex32> {
    let d: Vec<Complex32> = sym.windows(2).map(|w| w[1] * w[0].conj()).collect();
    let w: Complex32 = d.iter().take(150).map(|v| v * v / v.norm().max(1e-12)).sum();
    let rot = Complex32::from_polar(1.0, -w.arg() / 2.0);
    d.iter().map(|v| v * rot).collect()
}

fn dbpsk(d: &[Complex32]) -> Vec<u8> {
    d.iter().map(|v| (v.re < 0.0) as u8).collect()
}

/// DBPSK decided coherently: the carrier's phase from the squared symbols (which drops BPSK's 0/π) averaged over
/// ±`HALF` symbols, each symbol's sign against it, then the bit from two signs in a row. Near the noise it decodes
/// beacons the differential decision (each symbol against the noisy one before it) loses. Indexed as `dbpsk`:
/// bit k from symbols k and k+1.
fn dbpsk_coherent(sym: &[Complex32]) -> Vec<u8> {
    const HALF: usize = 12;
    if sym.len() < 2 {
        return Vec::new();
    }
    // the carrier offset per symbol, as in `steps`, taken out first so the average does not smear
    let w: Complex32 = sym
        .windows(2)
        .take(150)
        .map(|p| {
            let v = p[1] * p[0].conj();
            v * v / v.norm().max(1e-12)
        })
        .sum();
    let rot = w.arg() / 2.0;
    let z: Vec<Complex32> = sym.iter().enumerate().map(|(k, v)| v * Complex32::from_polar(1.0, -rot * k as f32)).collect();
    let sq: Vec<Complex32> = z.iter().map(|v| v * v / v.norm().max(1e-12)).collect();
    let mut acc: Complex32 = sq.iter().take(HALF + 1).sum();
    let mut phase = acc.arg() / 2.0;
    let mut signs = Vec::with_capacity(z.len());
    for k in 0..z.len() {
        if k > 0 {
            if k + HALF < sq.len() {
                acc += sq[k + HALF];
            }
            if k > HALF {
                acc -= sq[k - HALF - 1];
            }
            // the half angle is ambiguous by π: keep the branch nearest the last phase
            let mut p = acc.arg() / 2.0;
            while p - phase > std::f32::consts::FRAC_PI_2 {
                p -= std::f32::consts::PI;
            }
            while phase - p > std::f32::consts::FRAC_PI_2 {
                p += std::f32::consts::PI;
            }
            phase = p;
        }
        signs.push((z[k] * Complex32::from_polar(1.0, -phase)).re < 0.0);
    }
    signs.windows(2).map(|s| (s[0] != s[1]) as u8).collect()
}

/// DQPSK: the phase step's quadrant as two bits (d0 first): 0 → 00, π/2 → 01, π → 11, 3π/2 → 10.
fn dqpsk(d: &[Complex32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(d.len() * 2);
    for v in d {
        let q = ((v.arg() / std::f32::consts::FRAC_PI_2).round() as i32).rem_euclid(4);
        out.extend_from_slice(match q {
            0 => &[0, 0],
            1 => &[0, 1],
            2 => &[1, 1],
            _ => &[1, 0],
        });
    }
    out
}

/// A burst to a frame: SFD, header with its CRC, PSDU at 1 or 2 Mb/s, FCS. None: not DSSS at all; Some(None):
/// DSSS, but no good frame.
fn decode_burst(x: &[Complex32], tmpl: &[f32; SPS]) -> Option<Option<(Vec<u8>, f32)>> {
    let sym = symbols(x, tmpl)?;
    Some(frame_of(&sym))
}

fn frame_of(sym: &[Complex32]) -> Option<(Vec<u8>, f32)> {
    try_frame(sym).ok()
}

/// The frame in a burst's symbols, or why there is none (for `explain`).
fn try_frame(sym: &[Complex32]) -> Result<(Vec<u8>, f32), String> {
    // coherent first; the differential decision as a fallback (it copes better with a carrier that wanders)
    try_frame_with(sym, true).or_else(|e| try_frame_with(sym, false).map_err(|_| e))
}

fn try_frame_with(sym: &[Complex32], coherent: bool) -> Result<(Vec<u8>, f32), String> {
    let d = steps(sym);
    let raw = if coherent { dbpsk_coherent(sym) } else { dbpsk(&d) };
    let bits = descramble(&raw);
    // the SFD after a run of ones; one raw bit error turns into three after the descrambler, so allow a few
    // (the header's CRC still has the last word)
    let sfd: Vec<u8> = bits_lsb(SFD_LONG as u32, 16).collect();
    let errors = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(x, y)| x != y).count();
    let j = (32..bits.len().saturating_sub(16 + 48).min(300))
        .find(|&j| errors(&bits[j..j + 16], &sfd) <= 1 && bits[j - 32..j].iter().filter(|&&b| b == 1).count() >= 26)
        .ok_or("no long-preamble SFD")?;
    let h = &bits[j + 16..j + 64];
    let crc_rx = h[32..48].iter().fold(0u16, |v, &b| v << 1 | b as u16);
    let signal = value_lsb(&h[..8]);
    let length_us = value_lsb(&h[16..32]) as usize;
    if header_crc(&h[..32]) != crc_rx {
        return Err(format!("header CRC (SFD at {j}, signal {signal:#04x}, length {length_us} µs)"));
    }
    let body = j + 64;
    let short = || format!("burst ends before the PSDU ({length_us} µs from symbol {body} of {})", d.len());
    let (psdu, rate) = match signal {
        0x0A => (bits.get(body..body + length_us).ok_or_else(short)?.to_vec(), 1.0),
        0x14 => {
            // the scrambler runs on across the rate change: descramble the raw stream with 2 bits per step
            let mut raw2 = raw[..body].to_vec();
            raw2.extend(dqpsk(d.get(body..body + length_us).ok_or_else(short)?));
            (descramble(&raw2)[body..body + 2 * length_us].to_vec(), 2.0)
        }
        _ => return Err(format!("rate {signal:#04x} not decoded (CCK)")),
    };
    let bytes: Vec<u8> = psdu.chunks_exact(8).map(|c| value_lsb(c) as u8).collect();
    if bytes.len() < 28 {
        return Err(format!("{} bytes, too short", bytes.len()));
    }
    let (data, fcs) = bytes.split_at(bytes.len() - 4);
    if crc32(data) != u32::from_le_bytes([fcs[0], fcs[1], fcs[2], fcs[3]]) {
        return Err(format!("FCS ({} bytes at {rate} Mb/s, frame control {:02x})", bytes.len(), bytes[0]));
    }
    Ok((bytes, rate))
}

/// What became of each burst over the noise: start µs, length µs, and the outcome (for the example).
pub fn explain(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<(f64, f64, String)> {
    let mut x = iq.to_vec();
    if offset_hz != 0.0 {
        Mixer::new(offset_hz, fs).process(&mut x);
    }
    let tmpl = template();
    bursts(&x, MIN_BURST_US)
        .into_iter()
        .map(|(s, e)| {
            let b = &x[s..e];
            let power = b.iter().map(|v| v.norm_sqr()).sum::<f32>() / b.len() as f32;
            let what = match symbols(b, &tmpl) {
                None => "not DSSS".to_string(),
                Some(sym) => match try_frame(&sym) {
                    Ok((bytes, rate)) => format!("good: {} bytes at {rate} Mb/s, frame control {:02x}", bytes.len(), bytes[0]),
                    Err(why) => why,
                },
            };
            (s as f64 / fs * 1e6, (e - s) as f64 / fs * 1e6, format!("{what}; {:.1} dBFS", 10.0 * power.max(1e-12).log10()))
        })
        .collect()
}

/// Frames with a good FCS in a capture at 20 MS/s, the channel `offset_hz` from its centre.
pub fn decode(iq: &[Complex32], fs: f64, offset_hz: f64) -> (Vec<Frame>, u32) {
    if (fs - FS).abs() > 1.0 {
        return (Vec::new(), 0);
    }
    let mut x = iq.to_vec();
    if offset_hz != 0.0 {
        Mixer::new(offset_hz, fs).process(&mut x);
    }
    let tmpl = template();
    let mut frames = Vec::new();
    let mut dsss = 0;
    for (s, e) in bursts(&x, MIN_BURST_US) {
        let b = &x[s..e];
        // DSSS bursts count even without a good frame: "Wi-Fi, but no beacon caught" is not "not DSSS"
        let Some(decoded) = decode_burst(b, &tmpl) else { continue };
        dsss += 1;
        let Some((bytes, rate)) = decoded else { continue };
        let power = b.iter().map(|v| v.norm_sqr()).sum::<f32>() / b.len() as f32;
        frames.push(Frame { bytes, rate_mbps: rate, level_db: 10.0 * power.max(1e-12).log10(), at_us: s as f64 / fs * 1e6 });
    }
    (frames, dsss)
}

// ---------- the beacon ----------

fn mac(b: &[u8]) -> String {
    b.iter().map(|v| format!("{v:02x}")).collect::<Vec<_>>().join(":")
}

/// Security from the RSN element's key management suites (00-0F-AC:n), else WPA's vendor element, else the
/// capability's privacy bit.
fn security(rsn: Option<&[u8]>, wpa: bool, privacy: bool) -> String {
    if let Some(r) = rsn {
        // version 2, group cipher 4, pairwise count 2 + 4·n, AKM count 2 + 4·m
        let akms = (|| {
            let pc = u16::from_le_bytes([*r.get(6)?, *r.get(7)?]) as usize;
            let at = 8 + 4 * pc;
            let ac = u16::from_le_bytes([*r.get(at)?, *r.get(at + 1)?]) as usize;
            Some((0..ac).filter_map(|i| r.get(at + 2 + 4 * i..at + 6 + 4 * i)).filter(|s| s[..3] == [0x00, 0x0F, 0xAC]).map(|s| s[3]).collect::<Vec<u8>>())
        })()
        .unwrap_or_default();
        let has = |t: &[u8]| akms.iter().any(|a| t.contains(a));
        return match (has(&[2, 6]), has(&[8, 9]), has(&[1, 3, 5]), has(&[11, 12, 13]), has(&[18])) {
            (_, _, _, true, _) => "wpa3-enterprise",
            (_, _, true, _, _) => "wpa2-enterprise",
            (true, true, _, _, _) => "wpa2/wpa3",
            (false, true, _, _, _) => "wpa3",
            (_, _, _, _, true) => "owe",
            _ => "wpa2",
        }
        .to_string();
    }
    if wpa {
        "wpa".into()
    } else if privacy {
        "wep".into()
    } else {
        "open".into()
    }
}

/// A beacon or probe response to its network; None for other frames.
pub fn network_of(frame: &Frame) -> Option<Network> {
    let b = &frame.bytes[..frame.bytes.len() - 4];
    let (ftype, subtype) = (b[0] >> 2 & 3, b[0] >> 4);
    if ftype != 0 || !(subtype == 8 || subtype == 5) || b.len() < 36 {
        return None;
    }
    let bssid = &b[16..22];
    let interval_tu = u16::from_le_bytes([b[32], b[33]]);
    let capability = u16::from_le_bytes([b[34], b[35]]);
    let (mut ssid, mut channel, mut country, mut rsn, mut wpa) = (None, None, None, None, false);
    let (mut ht_primary, mut width_mhz) = (None, 20u16);
    let (mut rates, mut drone): (Vec<u8>, _) = (Vec::new(), None);
    let (mut ht, mut vht, mut he, mut eht) = (false, false, false, false);
    let mut i = 36;
    while i + 2 <= b.len() {
        let (id, len) = (b[i], b[i + 1] as usize);
        let Some(v) = b.get(i + 2..i + 2 + len) else { break };
        match id {
            0 => ssid = (!v.is_empty() && v.iter().any(|&c| c != 0)).then(|| String::from_utf8_lossy(v).into_owned()),
            1 | 50 => rates.extend(v.iter().map(|r| r & 0x7F)),
            3 if len == 1 => channel = Some(v[0]),
            7 if len >= 2 => country = Some(String::from_utf8_lossy(&v[..2]).into_owned()).filter(|c| c.chars().all(|ch| ch.is_ascii_alphabetic())),
            45 => ht = true,
            // HT operation: the primary channel (5 GHz beacons often leave out the DS parameter set), and 40 MHz
            61 if len >= 2 => {
                ht_primary = Some(v[0]);
                if v[1] & 0x04 != 0 {
                    width_mhz = width_mhz.max(40);
                }
            }
            // VHT operation: 80, 160 or 80+80 MHz
            192 if !v.is_empty() => {
                width_mhz = width_mhz.max(match v[0] {
                    1 => 80,
                    2 | 3 => 160,
                    _ => 0,
                });
            }
            48 => rsn = Some(v),
            191 => vht = true,
            221 if len >= 4 && v[..4] == [0x00, 0x50, 0xF2, 0x01] => wpa = true,
            221 => drone = drone.or_else(|| crate::remote_id::Drone::from_wifi(v)),
            255 if !v.is_empty() => match v[0] {
                35 => he = true,
                108 => eht = true,
                _ => {}
            },
            _ => {}
        }
        i += 2 + len;
    }
    let channel = channel.or(ht_primary);
    // rates in 500 kb/s units: 1, 2, 5.5, 11 Mb/s are DSSS/CCK (b), the rest OFDM (g in 2.4 GHz, a in 5 GHz)
    let mut standards = Vec::new();
    if rates.iter().any(|r| [2, 4, 11, 22].contains(r)) {
        standards.push("b");
    }
    if rates.iter().any(|r| ![2, 4, 11, 22].contains(r)) {
        standards.push(if channel.is_some_and(|c| c > 14) { "a" } else { "g" });
    }
    for (on, s) in [(ht, "n"), (vht, "ac"), (he, "ax"), (eht, "be")] {
        if on {
            standards.push(s);
        }
    }
    Some(Network {
        bssid: mac(bssid),
        ssid,
        channel,
        security: security(rsn, wpa, capability & 0x10 != 0),
        standards: standards.into_iter().map(String::from).collect(),
        interval_tu,
        country,
        beacons: 1,
        level_db: frame.level_db,
        local: bssid[0] & 0x02 != 0,
        width_mhz,
        drone,
    })
}

/// Networks heard in a capture of a Wi-Fi channel `offset_hz` from its centre, from DSSS and OFDM beacons; None
/// when there is no Wi-Fi burst of either kind.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let (mut frames, dsss) = decode(iq, fs, offset_hz);
    let (ofdm_frames, ofdm, points) = crate::wifi_ofdm::decode_with_points(iq, fs, offset_hz);
    frames.extend(ofdm_frames);
    if dsss == 0 && ofdm == 0 {
        return None;
    }
    let mut by_bssid: BTreeMap<String, Network> = BTreeMap::new();
    for n in frames.iter().filter_map(network_of) {
        match by_bssid.get_mut(&n.bssid) {
            Some(m) => {
                m.beacons += 1;
                m.level_db = m.level_db.max(n.level_db);
                if m.ssid.is_none() {
                    m.ssid = n.ssid;
                }
                // a drone flies on: the later beacon knows better
                m.drone = n.drone.or(m.drone.take());
            }
            None => {
                by_bssid.insert(n.bssid.clone(), n);
            }
        }
    }
    let mut networks: Vec<Network> = by_bssid.into_values().collect();
    networks.sort_by(|a, b| b.level_db.total_cmp(&a.level_db));
    let seconds = (iq.len() as f64 / fs) as f32;
    Some(Report { dsss, ofdm, frames: frames.len() as u32, networks, seconds, constellation: points.constellation() })
}

/// Centre of 2.4 GHz channel `ch` (1–14), Hz.
pub fn channel_hz(ch: u8) -> f64 {
    if ch == 14 { 2484e6 } else { 2407e6 + 5e6 * ch as f64 }
}

/// The 2.4 GHz channel nearest `hz`.
pub fn channel_of(hz: f64) -> u8 {
    if hz >= 2482e6 { 14 } else { ((hz - 2407e6) / 5e6).round().clamp(1.0, 13.0) as u8 }
}

// ---------- transmitter (tests and the demo) ----------

#[derive(Clone, Debug)]
pub struct SynthAp {
    pub bssid: [u8; 6],
    pub ssid: String,
    pub channel: u8,
    /// "open", "wpa2", "wpa3", "wpa2/wpa3".
    pub security: &'static str,
    /// Amplitude at the antenna, full scale.
    pub level: f32,
    /// Where in its 102.4 ms period the beacons go, ms.
    pub phase_ms: f64,
    /// More information elements for the end of the beacon, as they go on the air.
    pub elements: Vec<u8>,
}

/// A beacon frame with its FCS.
pub fn beacon(ap: &SynthAp, seq: u16, tsf_us: u64) -> Vec<u8> {
    let mut f = vec![0x80, 0x00, 0x00, 0x00];
    f.extend([0xFF; 6]);
    f.extend(ap.bssid);
    f.extend(ap.bssid);
    f.extend((seq << 4).to_le_bytes());
    f.extend(tsf_us.to_le_bytes());
    f.extend(100u16.to_le_bytes());
    let privacy = if ap.security == "open" { 0 } else { 0x10 };
    f.extend((0x0401u16 | privacy).to_le_bytes()); // ESS, short slot time
    let mut ie = |id: u8, v: &[u8]| {
        f.push(id);
        f.push(v.len() as u8);
        f.extend_from_slice(v);
    };
    ie(0, ap.ssid.as_bytes());
    ie(1, &[0x82, 0x84, 0x8B, 0x96, 0x0C, 0x12, 0x18, 0x24]);
    ie(3, &[ap.channel]);
    ie(5, &[0, 1, 0, 0]);
    ie(7, &[b'P', b'L', b' ', 1, 13, 20]);
    let akm: &[u8] = match ap.security {
        "wpa2" => &[2],
        "wpa3" => &[8],
        "wpa2/wpa3" => &[2, 8],
        _ => &[],
    };
    if !akm.is_empty() {
        let mut r = vec![1, 0, 0x00, 0x0F, 0xAC, 4, 1, 0, 0x00, 0x0F, 0xAC, 4, akm.len() as u8, 0];
        for a in akm {
            r.extend([0x00, 0x0F, 0xAC, *a]);
        }
        r.extend([0, 0]);
        ie(48, &r);
    }
    ie(50, &[0x30, 0x48, 0x60, 0x6C]);
    ie(45, &[0x2C, 0x01, 0x1B, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    f.extend_from_slice(&ap.elements);
    let fcs = crc32(&f);
    f.extend(fcs.to_le_bytes());
    f
}

/// The bits on air for a PSDU at 1 Mb/s with the long preamble, scrambled.
pub fn ppdu_bits(psdu: &[u8]) -> Vec<u8> {
    let mut bits: Vec<u8> = vec![1; 128];
    bits.extend(bits_lsb(SFD_LONG as u32, 16));
    let mut header: Vec<u8> = bits_lsb(0x0A, 8).chain(bits_lsb(0, 8)).chain(bits_lsb(psdu.len() as u32 * 8, 16)).collect();
    let crc = header_crc(&header);
    header.extend((0..16).rev().map(|i| (crc >> i & 1) as u8));
    bits.extend(header);
    bits.extend(psdu.iter().flat_map(|&b| bits_lsb(b as u32, 8)));
    // scrambler s[k] = d[k] ⊕ s[k−4] ⊕ s[k−7], started from 1101100 as the standard has it for long preambles
    let mut reg: [u8; 7] = [1, 1, 0, 1, 1, 0, 0];
    bits.iter()
        .map(|&d| {
            let s = d ^ reg[3] ^ reg[6];
            reg.rotate_right(1);
            reg[0] = s;
            s
        })
        .collect()
}

/// DBPSK Barker chips at 11 Mchip/s, band-limited and brought to 20 MS/s.
pub fn modulate(raw: &[u8]) -> Vec<Complex32> {
    let mut ph = Complex32::new(1.0, 0.0);
    let mut chips = Vec::with_capacity(raw.len() * 11);
    for &b in raw {
        if b == 1 {
            ph = -ph;
        }
        chips.extend(BARKER.iter().map(|c| ph * *c));
    }
    crate::filter::resample_poly(&chips, 20, 11)
}

/// Access points of the demo: a home network, a hidden one and a guest network on a virtual BSSID.
pub fn demo_aps(channel: u8) -> Vec<SynthAp> {
    vec![
        SynthAp { bssid: [0x50, 0xC7, 0xBF, 0x12, 0x34, 0x56], ssid: "Dom pod lipą".into(), channel, security: "wpa2/wpa3", level: 0.35, phase_ms: 13.0, elements: Vec::new() },
        SynthAp { bssid: [0x52, 0xC7, 0xBF, 0x12, 0x34, 0x57], ssid: "Dom pod lipą — goście".into(), channel, security: "open", level: 0.35, phase_ms: 41.0, elements: Vec::new() },
        SynthAp { bssid: [0xD8, 0x07, 0xB6, 0xAA, 0xBB, 0xCC], ssid: String::new(), channel, security: "wpa2", level: 0.08, phase_ms: 77.0, elements: Vec::new() },
    ]
}

/// The demo's other channel: one café network, WPA3 only.
pub fn demo_cafe(channel: u8) -> Vec<SynthAp> {
    vec![SynthAp { bssid: [0x9C, 0x53, 0x22, 0x0F, 0xE1, 0x70], ssid: "Kawiarnia Retriever".into(), channel, security: "wpa3", level: 0.2, phase_ms: 55.0, elements: Vec::new() }]
}

/// A drone's Remote ID beacon on the demo's channel, 600 m north-east of a place and coming back.
pub fn demo_drone(channel: u8, lat: f64, lon: f64) -> SynthAp {
    use crate::remote_id::{DEMO_SERIAL, basic_id, location, operator_at, wifi_element, words};
    let flight = [basic_id(2, DEMO_SERIAL), location(lat + 0.004, lon + 0.006, 62.0, 215.0, 8.5)];
    let elements = wifi_element(0, &[&flight[..], &[operator_at(lat + 0.002, lon + 0.006), words(3, "Demo flight")]].concat());
    SynthAp { bssid: [0x62, 0x60, 0x1F, 0x00, 0x00, 0x01], ssid: "RID-DEMO0001".into(), channel, security: "open", level: 0.12, phase_ms: 90.0, elements }
}

/// cs8 at `fs` (20 MS/s) with the APs' beacons, the channel `offset_hz` from the centre, `t0` seconds into their
/// schedule, a little carrier offset and noise.
pub fn synth_capture(aps: &[SynthAp], fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u64) -> Vec<u8> {
    synth_with(aps, fs, offset_hz, t0, seconds, seed, &|f| modulate(&ppdu_bits(f)))
}

/// As `synth_capture`, the beacons as 802.11a/g OFDM at 6 Mb/s (5 GHz access points).
pub fn synth_capture_ofdm(aps: &[SynthAp], fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u64) -> Vec<u8> {
    synth_with(aps, fs, offset_hz, t0, seconds, seed, &|f| crate::wifi_ofdm::modulate(f, 6.0, 0x5D))
}

fn synth_with(aps: &[SynthAp], fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u64, wave_of: &dyn Fn(&[u8]) -> Vec<Complex32>) -> Vec<u8> {
    let n = (fs * seconds) as usize;
    let mut x = vec![Complex32::new(0.0, 0.0); n];
    let period = 0.1024;
    for (i, ap) in aps.iter().enumerate() {
        let mut k = ((t0 - ap.phase_ms / 1e3) / period).floor() as i64;
        loop {
            let t = k as f64 * period + ap.phase_ms / 1e3 - t0;
            k += 1;
            if t >= seconds {
                break;
            }
            let wave = wave_of(&beacon(ap, (k as u16) & 0xFFF, (t * 1e6) as u64));
            let start = (t * fs).round() as i64;
            // each AP's own small carrier offset
            let cfo = 2.0 * std::f64::consts::PI * (15e3 * (i as f64 - 1.0) + offset_hz) / fs;
            for (j, v) in wave.iter().enumerate() {
                let at = start + j as i64;
                if at < 0 || at as usize >= n {
                    continue;
                }
                x[at as usize] += v * ap.level * Complex32::from_polar(1.0, (cfo * at as f64) as f32);
            }
        }
    }
    let mut st = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut u = || {
        st ^= st << 13;
        st ^= st >> 7;
        st ^= st << 17;
        (st >> 11) as f32 / (1u64 << 53) as f32 - 0.5
    };
    let mut out = Vec::with_capacity(2 * n);
    for v in x {
        let w = v + Complex32::new(u(), u()) * 0.03;
        out.push((w.re * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
        out.push((w.im * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;

    #[test]
    fn header_crc_matches_the_standards_example() {
        // IEEE 802.11, PHY CRC example: DBPSK, PPDU of 192 µs; bits leftmost first in time
        let bits: Vec<u8> = "01010000000000000000001100000000".bytes().map(|c| c - b'0').collect();
        let crc = header_crc(&bits);
        let sent: String = (0..16).rev().map(|i| if crc >> i & 1 == 1 { '1' } else { '0' }).collect();
        assert_eq!(sent, "0101101101010111");
    }

    #[test]
    fn crc32_of_a_known_string() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn scrambler_and_descrambler_undo_each_other() {
        let psdu: Vec<u8> = (0..40).collect();
        let raw = ppdu_bits(&psdu);
        let bits = descramble(&raw);
        // after the first 7 bits the descrambler is in step: 128 ones, then the SFD
        assert!(bits[7..128].iter().all(|&b| b == 1));
        assert_eq!(value_lsb(&bits[128..144]) as u16, SFD_LONG);
    }

    #[test]
    fn decodes_its_own_beacons() {
        let aps = demo_aps(6);
        let x = cs8_to_complex(&synth_capture(&aps, FS, 0.0, 0.0, 0.25, 1));
        let r = report(&x, FS, 0.0).expect("report");
        assert_eq!(r.networks.len(), 3, "{r:?}");
        let home = r.networks.iter().find(|n| n.bssid == "50:c7:bf:12:34:56").unwrap();
        assert_eq!(home.ssid.as_deref(), Some("Dom pod lipą"));
        assert_eq!(home.security, "wpa2/wpa3");
        assert_eq!(home.channel, Some(6));
        assert_eq!(home.country.as_deref(), Some("PL"));
        assert_eq!(home.standards, ["b", "g", "n"]);
        assert!(home.beacons >= 2);
        let guest = r.networks.iter().find(|n| n.bssid.starts_with("52:")).unwrap();
        assert!(guest.local);
        assert_eq!(guest.security, "open");
        let hidden = r.networks.iter().find(|n| n.bssid.starts_with("d8:")).unwrap();
        assert_eq!(hidden.ssid, None);
        assert_eq!(hidden.security, "wpa2");
    }

    #[test]
    fn decodes_off_centre_and_with_clock_drift() {
        let aps = demo_aps(1);
        let x = cs8_to_complex(&synth_capture(&aps[..1], FS, 1.5e6, 0.0, 0.12, 2));
        // the access point's clock 40 ppm fast: stretch by linear interpolation
        let eps = 40e-6;
        let y: Vec<Complex32> = (0..((x.len() as f64) / (1.0 + eps)) as usize - 1)
            .map(|i| {
                let t = i as f64 * (1.0 + eps);
                let (k, f) = (t.floor() as usize, (t - t.floor()) as f32);
                x[k] * (1.0 - f) + x[k + 1] * f
            })
            .collect();
        let r = report(&y, FS, 1.5e6).expect("report");
        assert_eq!(r.networks.len(), 1, "{r:?}");
        assert_eq!(r.networks[0].ssid.as_deref(), Some("Dom pod lipą"));
    }

    #[test]
    fn a_drone_among_the_networks() {
        let aps = [demo_aps(6).remove(0), demo_drone(6, 10.0, 20.0)];
        let x = cs8_to_complex(&synth_capture(&aps, FS, 0.0, 0.0, 0.12, 4));
        let r = report(&x, FS, 0.0).expect("report");
        let drones: Vec<_> = r.networks.iter().filter_map(|n| n.drone.as_ref()).collect();
        assert_eq!((r.networks.len(), drones.len()), (2, 1), "{r:?}");
        assert_eq!((drones[0].id.as_deref(), drones[0].status, drones[0].height_m), (Some("0000DEMO0001"), Some("airborne"), Some(62.0)));
    }

    #[test]
    fn noise_is_not_wifi() {
        let x = cs8_to_complex(&synth_capture(&[], FS, 0.0, 0.0, 0.05, 3));
        assert!(report(&x, FS, 0.0).is_none());
    }

    #[test]
    fn two_mbps_psdu_decodes() {
        // header at 1 Mb/s, PSDU at 2 Mb/s (DQPSK), scrambled as one stream
        let ap = &demo_aps(11)[0];
        let psdu = beacon(ap, 7, 1234);
        let mut bits: Vec<u8> = vec![1; 128];
        bits.extend(bits_lsb(SFD_LONG as u32, 16));
        let mut header: Vec<u8> = bits_lsb(0x14, 8).chain(bits_lsb(0, 8)).chain(bits_lsb(psdu.len() as u32 * 4, 16)).collect();
        let crc = header_crc(&header);
        header.extend((0..16).rev().map(|i| (crc >> i & 1) as u8));
        bits.extend(header);
        bits.extend(psdu.iter().flat_map(|&b| bits_lsb(b as u32, 8)));
        let mut reg: [u8; 7] = [1, 1, 0, 1, 1, 0, 0];
        let raw: Vec<u8> = bits
            .iter()
            .map(|&d| {
                let s = d ^ reg[3] ^ reg[6];
                reg.rotate_right(1);
                reg[0] = s;
                s
            })
            .collect();
        // 192 DBPSK symbols, then DQPSK dibits
        let mut ph = Complex32::new(1.0, 0.0);
        let mut chips = Vec::new();
        let step = |p: Complex32, q: i32| p * Complex32::from_polar(1.0, q as f32 * std::f32::consts::FRAC_PI_2);
        for &b in &raw[..192] {
            ph = step(ph, 2 * b as i32);
            chips.extend(BARKER.iter().map(|c| ph * *c));
        }
        for d in raw[192..].chunks_exact(2) {
            let q = match (d[0], d[1]) {
                (0, 0) => 0,
                (0, 1) => 1,
                (1, 1) => 2,
                _ => 3,
            };
            ph = step(ph, q);
            chips.extend(BARKER.iter().map(|c| ph * *c));
        }
        let mut x = vec![Complex32::new(0.0, 0.0); 4000];
        x.extend(crate::filter::resample_poly(&chips, 20, 11).iter().map(|v| v * 0.4));
        x.extend(vec![Complex32::new(0.0, 0.0); 4000]);
        let mut st = 9u64;
        for v in x.iter_mut() {
            st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *v += Complex32::new((st >> 40) as f32 / (1u64 << 24) as f32 - 0.5, (st >> 20 & 0xFFFFF) as f32 / (1u64 << 20) as f32 - 0.5) * 0.02;
        }
        let (frames, _) = decode(&x, FS, 0.0);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].rate_mbps, 2.0);
        assert_eq!(frames[0].bytes, psdu);
    }
}
