//! Packet radio at 9600 bit/s (G3RUH): AX.25 frames sent as two-level FSK straight onto the FM carrier, ±3 kHz,
//! scrambled by 1 + x¹² + x¹⁷ so that the levels keep changing. Amateur satellites send their telemetry this way on
//! 70 cm and 2 m, and so do packet nodes and some APRS. Read here: who sends to whom, through which digipeaters,
//! the kind of frame, and what a UI frame says: beacons and telemetry are sent to everybody. What two stations say to
//! each other over a connection, or in an APRS message, is left alone.
//!
//! The way in: the channel's discriminator, a running mean over a bit against the noise, every bit phase tried,
//! the descrambler, NRZI and HDLC as for APRS, and the frame's FCS.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::aprs::{Hdlc, address, fcs, nrzi_levels};

const BAUD: f64 = 9600.0;
/// ±3 kHz of deviation, the bit rate's half as the highest tone, and room for a satellite's Doppler.
const HALF_WIDTH_HZ: f64 = 10e3;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Packet {
    /// Its end, seconds from the start of the capture.
    pub at_s: f64,
    pub source: String,
    pub dest: String,
    /// Digipeaters, with an asterisk on those it has been through.
    pub via: Vec<String>,
    /// UI (unnumbered information: beacons, telemetry, APRS), I (a connection's data), S (a connection's
    /// acknowledgements), U (setting up or ending one).
    pub kind: &'static str,
    pub bytes: usize,
    /// A UI frame's content when it is text, on one line.
    pub text: Option<String>,
    /// Otherwise its octets in hex; every satellite has a layout of its own.
    pub data: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub packets: Vec<Packet>,
    pub seconds: f64,
}

/// What a UI frame carries, as text or in hex.
fn content(info: &[u8]) -> (Option<String>, Option<String>) {
    // ":N0CALL-9 :hello": an APRS message for one station, unless it is a bulletin
    if info.is_empty() || (info[0] == b':' && info.get(10) == Some(&b':') && !info[1..].starts_with(b"BLN")) {
        return (None, None);
    }
    let text = std::str::from_utf8(info).ok().map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "));
    match text.filter(|s| !s.is_empty() && !s.chars().any(char::is_control)) {
        Some(s) => (Some(s), None),
        None => (None, Some(info.iter().map(|v| format!("{v:02x}")).collect())),
    }
}

/// The addresses, the kind and the content of an AX.25 frame without its FCS.
fn read(f: &[u8]) -> Option<Packet> {
    let mut calls = Vec::new();
    let mut i = 0;
    loop {
        let (call, bit7, last) = address(f.get(i..i + 7)?)?;
        calls.push((call, bit7));
        i += 7;
        if last {
            break;
        }
        if calls.len() == 10 {
            return None;
        }
    }
    let control = *f.get(i)?;
    if calls.len() < 2 {
        return None;
    }
    let kind = if control & 1 == 0 {
        "I"
    } else if control & 3 == 1 {
        "S"
    } else if control & !0x10 == 0x03 {
        "UI"
    } else {
        "U"
    };
    // after the control field and the protocol identifier
    let (text, data) = if kind == "UI" { content(f.get(i + 2..).unwrap_or(&[])) } else { (None, None) };
    Some(Packet {
        at_s: 0.0,
        dest: calls[0].0.clone(),
        source: calls[1].0.clone(),
        via: calls[2..].iter().map(|(c, h)| if *h { format!("{c}*") } else { c.clone() }).collect(),
        kind,
        bytes: f.len(),
        text,
        data,
    })
}

/// Packets in the channel `offset_hz` from the centre of a capture.
pub fn scan(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Packet> {
    if fs < 60e3 || offset_hz.abs() + HALF_WIDTH_HZ > fs / 2.0 {
        return Vec::new();
    }
    let (rate, freq, _) = crate::fm::discriminate(iq, fs, offset_hz, HALF_WIDTH_HZ, 96e3);
    let spb = rate / BAUD;
    let n = freq.len();
    if (n as f64) < 400.0 * spb {
        return Vec::new();
    }
    let mut run = vec![0f64; n + 1];
    for (i, &v) in freq.iter().enumerate() {
        run[i + 1] = run[i] + v as f64;
    }
    let mean = |a: usize, b: usize| ((run[b.min(n)] - run[a.min(n)]) / (b.min(n) - a.min(n)).max(1) as f64) as f32;
    // the mean over most of a bit, less the mean over 64 bits: the levels without the carrier's offset
    let (bit, slow) = ((0.8 * spb) as usize, (64.0 * spb) as usize);
    let level: Vec<f32> = (0..n)
        .map(|i| mean(i.saturating_sub(bit / 2), i + bit - bit / 2) - mean(i.saturating_sub(slow / 2), i + slow / 2))
        .collect();
    let mut out: Vec<Packet> = Vec::new();
    let phases = 8;
    for ph in 0..phases {
        let (mut hdlc, mut sh, mut last) = (Hdlc::default(), 0u32, 0u8);
        let mut k = 0;
        loop {
            let t = ph as f64 * spb / phases as f64 + k as f64 * spb;
            let Some(&v) = level.get(t.round() as usize) else { break };
            k += 1;
            // descramble: the bit and the ones 12 and 17 before it
            let y = (v > 0.0) as u32;
            let x = (y ^ (sh >> 11) ^ (sh >> 16)) as u8 & 1;
            sh = (sh << 1 | y) & 0x1FFFF;
            // NRZI: no change is a one
            let bit = x == last;
            last = x;
            if let Some(f) = hdlc.push(bit) {
                let Some(mut p) = read(&f) else { continue };
                p.at_s = t / rate;
                if !out.iter().any(|q| (q.at_s - p.at_s).abs() < 0.01 && Packet { at_s: q.at_s, ..p.clone() } == *q) {
                    out.push(p);
                }
            }
        }
    }
    out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    out
}

/// For recognition: packets in a capture, in the channel `offset_hz` from its centre, if there were any.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let packets = scan(iq, fs, offset_hz);
    (!packets.is_empty()).then(|| Report { packets, seconds: iq.len() as f64 / fs })
}

// ---------- synthetic packets, for tests and the demo ----------

/// An AX.25 frame with its FCS: addresses (the last one marked), control, PID F0 for UI frames, the content.
pub fn frame(dest: &str, source: &str, via: &[&str], control: u8, info: &[u8]) -> Vec<u8> {
    let calls: Vec<&str> = [dest, source].into_iter().chain(via.iter().copied()).collect();
    let mut out = Vec::new();
    for (k, call) in calls.iter().enumerate() {
        let (base, ssid) = call.split_once('-').map_or((*call, 0), |(b, s)| (b, s.parse::<u8>().unwrap_or(0)));
        out.extend((0..6).map(|j| base.as_bytes().get(j).copied().unwrap_or(b' ') << 1));
        out.push(0x60 | (ssid & 15) << 1 | (k == calls.len() - 1) as u8);
    }
    out.push(control);
    if control & !0x10 == 0x03 {
        out.push(0xF0);
    }
    out.extend(info);
    let c = fcs(&out);
    out.extend(c.to_le_bytes());
    out
}

/// The frame on the air: flags before and after, NRZI, the scrambler, levels smoothed to about the bit rate's half
/// and FM at ±3 kHz around `offset_hz`, `rate` times the nominal bit rate.
pub fn modulate(frame_with_fcs: &[u8], fs: f64, offset_hz: f64, rate: f64, amp: f32) -> Vec<Complex32> {
    let mut sh = 0u32;
    let chips: Vec<f32> = nrzi_levels(frame_with_fcs, 24, 4)
        .into_iter()
        .map(|l| {
            let y = l as u32 ^ (sh >> 11) ^ (sh >> 16);
            sh = (sh << 1 | (y & 1)) & 0x1FFFF;
            if y & 1 == 1 { 1.0 } else { -1.0 }
        })
        .collect();
    let spb = fs / (BAUD * rate);
    let raw: Vec<f32> = (0..(chips.len() as f64 * spb) as usize).map(|i| chips[((i as f64 / spb) as usize).min(chips.len() - 1)]).collect();
    let taps = ((4.0 * spb) as usize).clamp(9, 255) | 1;
    let smooth = crate::filter::convolve_same_real(&raw, &crate::filter::lowpass(taps, 0.6 * BAUD, fs));
    let mut ph = 0f64;
    smooth
        .iter()
        .map(|&v| {
            ph += 2.0 * std::f64::consts::PI * (offset_hz + 3000.0 * v as f64) / fs;
            Complex32::from_polar(amp, ph as f32)
        })
        .collect()
}

/// The demo's satellite: a telemetry beacon to CQ every 10 s, at 2, 12…, made up as its call sign is.
pub fn add_demo(x: &mut [Complex32], fs: f64, offset_hz: f64, t0: f64) {
    if offset_hz.abs() + HALF_WIDTH_HZ > fs / 2.0 {
        return;
    }
    let packet = modulate(&frame("CQ", "DEMSAT", &[], 0x03, b"DEMSAT telemetry: battery 7.9 V, 12 C, panels 1.8 W, up 41 days"), fs, offset_hz, 1.0, 0.3);
    let mut at = 2.0 + ((t0 - 2.0) / 10.0).ceil() * 10.0;
    while at < t0 + x.len() as f64 / fs {
        for (o, v) in x.iter_mut().skip(((at - t0) * fs) as usize).zip(&packet) {
            *o += *v;
        }
        at += 10.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::{Rng, drift};

    fn on_air(frames: &[Vec<u8>], fs: f64, offset_hz: f64, snr_db: f32, ppm: f64, seed: u64) -> Vec<Complex32> {
        let mut x = vec![Complex32::default(); (0.02 * fs) as usize];
        for f in frames {
            x.extend(modulate(f, fs, offset_hz, 1.0 - 3e-5, 1.0));
            x.extend(vec![Complex32::default(); (0.01 * fs) as usize]);
        }
        let mut x = drift(&x, ppm);
        // the noise in the 20 kHz the signal takes
        let sigma = (fs / 20e3).sqrt() as f32 * 10f32.powf(-snr_db / 20.0) / std::f32::consts::SQRT_2;
        let mut r = Rng(seed);
        for v in &mut x {
            *v += Complex32::new(r.gauss() * sigma, r.gauss() * sigma);
        }
        x
    }

    #[test]
    fn a_satellite_beacon_and_a_connection_are_read_through_noise_doppler_and_drift() {
        let fs = 240e3;
        let telemetry: Vec<u8> = (0..200u32).map(|i| (i * 37 + 5) as u8).collect();
        let frames = [frame("CQ", "DEMSAT", &[], 0x03, &telemetry), frame("DEMO-1", "DEMO-7", &["NODE-2"], 0x10, b"hello")];
        // the satellite 7 kHz off where the channel was put, as Doppler leaves it
        let x = on_air(&frames, fs, 27e3, 15.0, 20.0, 4);
        let got = scan(&x, fs, 20e3);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!((got[0].source.as_str(), got[0].dest.as_str(), got[0].kind, got[0].bytes), ("DEMSAT", "CQ", "UI", 216));
        let hex: String = telemetry.iter().map(|v| format!("{v:02x}")).collect();
        assert_eq!((got[0].text.as_deref(), got[0].data.as_deref()), (None, Some(hex.as_str())));
        assert_eq!((got[1].source.as_str(), got[1].via.clone(), got[1].kind), ("DEMO-7", vec!["NODE-2".to_string()], "I"));
        // what the two say to each other is theirs
        assert_eq!((&got[1].text, &got[1].data), (&None, &None));
    }

    #[test]
    fn content_is_text_when_it_reads_as_text() {
        let say = |s: &str| (Some(s.to_string()), None);
        assert_eq!(content(b"DEMSAT  7.9 V\r\n12 C\r"), say("DEMSAT 7.9 V 12 C"));
        assert_eq!(content(&[0x01, b'A', 0xFF]), (None, Some("0141ff".into())));
        assert_eq!(content(b""), (None, None));
        // APRS at 9600: a position, a bulletin, a message to one station
        assert_eq!(content(b"!0000.00N/00000.00E>"), say("!0000.00N/00000.00E>"));
        assert_eq!(content(b":BLN1     :net at 20:00"), say(":BLN1 :net at 20:00"));
        assert_eq!(content(b":N0CALL-9 :hello{1"), (None, None));
    }

    #[test]
    fn inverted_fm_reads_the_same() {
        let fs = 96e3;
        let f = frame("CQ", "DEMSAT", &[], 0x03, b"0123456789abcdef");
        let x: Vec<Complex32> = on_air(&[f], fs, 0.0, 20.0, 0.0, 1).into_iter().map(|v| v.conj()).collect();
        assert_eq!(scan(&x, fs, 0.0).len(), 1);
    }

    #[test]
    fn noise_and_slow_afsk_give_nothing() {
        let fs = 96e3;
        let mut r = Rng(7);
        let noise: Vec<Complex32> = (0..fs as usize / 2).map(|_| Complex32::new(r.gauss(), r.gauss())).collect();
        assert!(scan(&noise, fs, 0.0).is_empty());
        let f = crate::aprs::Frame { dest: "APRS".into(), source: "DEMO-1".into(), path: vec![], info: b">test".to_vec() };
        let afsk = crate::aprs::synth_packet(&f, fs, 0.0, 1.0, 1.0);
        assert!(scan(&afsk, fs, 0.0).is_empty());
    }
}
