//! Digital selective calling (ITU-R M.493): ships and coast stations call one station, a group, the ships of an area or
//! all ships, and send distress alerts, on VHF channel 70, 156.525 MHz, everywhere, and on medium and short waves
//! (`dsc_live.rs`). Read here: the kind of call, its category, who calls (an MMSI, as public as in AIS), whom, the nature
//! of a distress, where the ship was and when, the telecommands and the working channel or frequency proposed. A
//! telephone number that a ship asks a coast station to connect it to is left out.
//!
//! On channel 70 it is 1200 bit/s, the audio switching between 2100 Hz (B, 0) and 1300 Hz (Y, 1) over FM. The way in: the
//! channel's discriminator, each tone's strength over a bit, every bit phase tried, the phasing sequence found by its
//! characters, each character from its first (DX) or second (RX) copy, whichever the ten-bit code finds whole, and the
//! error-check character over the call.

use rustfft::num_complex::Complex32;
use serde::Serialize;

/// Channel 70, the same everywhere.
pub const CHANNEL_HZ: f64 = 156.525e6;
pub(crate) const BAUD: f64 = 1200.0;
/// The higher tone is B (0), the lower Y (1).
const B_HZ: f64 = 2100.0;
const Y_HZ: f64 = 1300.0;
pub(crate) const DX_PHASING: u8 = 125;
/// Acknowledgement asked for, acknowledgement, anything else.
pub(crate) const EOS: [u8; 3] = [117, 122, 127];
pub(crate) const FORMATS: [u8; 6] = [102, 112, 114, 116, 120, 123];
/// No information, in a field that has none.
const NONE: u8 = 126;
/// The telecommand that asks where a ship is.
const POSITION: u8 = 121;
/// More characters than any call has.
pub(crate) const MAX_CHARS: usize = 40;

/// One call: what kind, from whom, to whom.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Call {
    /// Its phasing, seconds from the start of the capture.
    pub at_s: f64,
    /// Where it was heard.
    pub hz: f64,
    /// 112 distress alert, 116 all ships, 114 a group, 120 one station, 123 one station through the automatic
    /// service, 102 the ships of an area.
    pub format: u8,
    /// 100 routine, 108 safety, 110 urgency, 112 distress; none in a distress alert, which is distress by its format.
    pub category: Option<u8>,
    /// Who calls: nine digits.
    pub from: String,
    /// The station or group called; none for all ships and for an area.
    pub to: Option<String>,
    /// The ship in distress, in a relay or an acknowledgement of somebody's alert, when it is known.
    pub distress_of: Option<String>,
    /// 100 fire or explosion … 110 man overboard, 111 EPIRB.
    pub nature: Option<u8>,
    /// Where the ship in distress is, to a minute of arc, when its radio knows; or one that was asked where it is.
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// When it was there, "14:05" UTC.
    pub utc: Option<String>,
    /// 100 any telephony, 101 duplex telephony, 103 polling, 104 unable to comply, 105 end of call, 106 data,
    /// 109 J3E telephony, 110 distress acknowledgement, 112 distress relay, 113 and 115 teleprinter, 118 test,
    /// 121 position update.
    pub telecommand: Option<u8>,
    pub telecommand2: Option<u8>,
    /// The VHF working channel proposed.
    pub channel: Option<u16>,
    /// The working frequency proposed below 30 MHz: where the station that is called receives, or the one that answers,
    /// and where it sends if that is another one.
    pub working_hz: Vec<f64>,
    /// 117 asks for an acknowledgement, 122 is one, 127 neither.
    pub eos: u8,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub calls: Vec<Call>,
    pub seconds: f64,
}

/// A character's ten bits as sent: the symbol's seven bits from the lowest, then how many of them are B (0), from
/// the highest bit of that count.
pub(crate) const fn bits_of(symbol: u8) -> [u8; 10] {
    let mut b = [0u8; 10];
    let zeros = 7 - (symbol & 0x7F).count_ones() as u8;
    let mut k = 0;
    while k < 10 {
        b[k] = if k < 7 { symbol >> k & 1 } else { zeros >> (9 - k) & 1 };
        k += 1;
    }
    b
}

/// The symbol in ten bits, if their count agrees.
fn symbol_of(b: &[u8]) -> Option<u8> {
    let s = (0..7).fold(0u8, |v, k| v | (b[k] & 1) << k);
    let zeros = b[7] << 2 | b[8] << 1 | b[9];
    (zeros == 7 - s.count_ones() as u8).then_some(s)
}

/// Nine digits from five characters (the tenth digit is a padding zero).
fn mmsi(c: &[u8]) -> Option<String> {
    let c = c.get(..5)?;
    if c.iter().any(|&v| v > 99) {
        return None;
    }
    let s: String = c.iter().map(|v| format!("{v:02}")).collect();
    Some(s[..9].to_string())
}

/// A VHF channel from a frequency field: a leading 9 says the rest is a channel number.
fn channel(c: &[u8]) -> Option<u16> {
    let c = c.get(..3)?;
    if c.iter().any(|&v| v > 99) || c[0] / 10 != 9 {
        return None;
    }
    let ch = (c[1] % 10) as u16 * 100 + c[2] as u16;
    (ch > 0).then_some(ch)
}

/// Frequencies in multiples of 100 Hz (three characters), or of 10 Hz after a 4 (four). Nothing else begins like them.
fn frequencies(c: &[u8]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut c = c;
    for _ in 0..2 {
        let (size, unit) = match c.first() {
            Some(0..=29) => (3, 100.0),
            Some(40..=42) => (4, 10.0),
            _ => break,
        };
        let Some(digits) = c.get(..size).filter(|d| d.iter().all(|&v| v <= 99)) else { break };
        let hz = digits.iter().fold(0, |n, &v| n * 100 + v as u32) as f64 * unit - if size == 4 { 400e6 } else { 0.0 };
        if !(1.6e6..30e6).contains(&hz) {
            break;
        }
        if !out.contains(&hz) {
            out.push(hz);
        }
        c = &c[size..];
    }
    out
}

/// A place in five characters: the quadrant (0 NE, 1 NW, 2 SE, 3 SW), then degrees and minutes of latitude and of
/// longitude. Ten nines when the ship does not know.
fn place(c: &[u8]) -> Option<(f64, f64)> {
    let c = c.get(..5).filter(|c| c.iter().all(|&v| v <= 99))?;
    let d: Vec<u32> = c.iter().flat_map(|&v| [v as u32 / 10, v as u32 % 10]).collect();
    let (lat, lat_min) = (d[1] * 10 + d[2], d[3] * 10 + d[4]);
    let (lon, lon_min) = (d[5] * 100 + d[6] * 10 + d[7], d[8] * 10 + d[9]);
    let of = |deg: u32, min: u32, south_or_west: bool| (deg as f64 + min as f64 / 60.0) * if south_or_west { -1.0 } else { 1.0 };
    let at = (of(lat, lat_min, d[0] >= 2), of(lon, lon_min, d[0] % 2 == 1));
    (d[0] <= 3 && lat_min < 60 && lon_min < 60 && at.0.abs() <= 90.0 && at.1.abs() <= 180.0).then_some(at)
}

/// The nature of a distress, the place and the time (8888 when it is not known), which come one after another.
fn distress_facts(call: &mut Call, c: &[u8]) {
    call.nature = c.first().copied().filter(|n| (100..=111).contains(n));
    (call.lat, call.lon) = c.get(1..).and_then(place).unzip();
    call.utc = c.get(6..8).and_then(time);
}

fn time(c: &[u8]) -> Option<String> {
    (c[0] < 24 && c[1] < 60).then(|| format!("{:02}:{:02}", c[0], c[1]))
}

fn told(v: Option<&u8>) -> Option<u8> {
    v.copied().filter(|&v| v != NONE)
}

/// The call from its format specifier and the characters between it and the end of sequence.
pub(crate) fn parse(format: u8, c: &[u8], eos: u8) -> Option<Call> {
    let mut call = Call {
        at_s: 0.0,
        hz: CHANNEL_HZ,
        format,
        category: None,
        from: String::new(),
        to: None,
        distress_of: None,
        nature: None,
        lat: None,
        lon: None,
        utc: None,
        telecommand: None,
        telecommand2: None,
        channel: None,
        working_hz: Vec::new(),
        eos,
    };
    // where the category, the caller and the first telecommand are
    let at = match format {
        112 => {
            call.from = mmsi(c)?;
            distress_facts(&mut call, &c[5..]);
            return Some(call);
        }
        116 => 0,
        114 | 120 | 123 => {
            call.to = mmsi(c);
            5
        }
        // the address is an area of the chart
        102 => 5,
        _ => return None,
    };
    call.category = c.get(at).copied().filter(|v| [100, 108, 110, 112].contains(v));
    call.from = mmsi(c.get(at + 1..)?)?;
    call.telecommand = told(c.get(at + 6));
    let rest = c.get(at + 7..).unwrap_or(&[]);
    if call.category == Some(112) {
        // a relay or an acknowledgement: who is in distress (126 five times when nobody knows), why, where and when
        call.distress_of = mmsi(rest);
        distress_facts(&mut call, rest.get(5..).unwrap_or(&[]));
    } else {
        call.telecommand2 = told(rest.first());
        let about = rest.get(1..).unwrap_or(&[]);
        call.channel = channel(about);
        // a place after 55, or without it and with its time in the answer to who asks for one
        let asked = call.telecommand == Some(POSITION);
        if about.first() == Some(&55) {
            (call.lat, call.lon) = place(&about[1..]).unzip();
        } else if asked && eos == 122 {
            (call.lat, call.lon) = place(about).unzip();
            call.utc = about.get(6..8).and_then(time);
        } else if !asked {
            call.working_hz = frequencies(about);
        }
    }
    Some(call)
}

/// Each tone's strength over the bit that starts at each sample: |Σ x·e^(−jωn)| over one bit, from running sums.
fn strength(x: &[f32], rate: f64, f: f64, len: usize) -> Vec<f32> {
    let w = -2.0 * std::f64::consts::PI * f / rate;
    let (mut re, mut im) = (vec![0f64; x.len() + 1], vec![0f64; x.len() + 1]);
    for (n, &v) in x.iter().enumerate() {
        let p = w * n as f64;
        re[n + 1] = re[n] + v as f64 * p.cos();
        im[n + 1] = im[n] + v as f64 * p.sin();
    }
    (0..x.len().saturating_sub(len)).map(|i| (re[i + len] - re[i]).hypot(im[i + len] - im[i]) as f32).collect()
}

/// The characters of one sequence, its error-check character agreeing.
pub(crate) struct Sequence {
    /// Its phasing, seconds from the start of the sound.
    pub at_s: f64,
    pub format: u8,
    /// Between the format specifier and the end of sequence.
    pub content: Vec<u8>,
    pub eos: u8,
}

/// Calls in the channel `offset_hz` from the centre of a capture.
pub fn scan(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Call> {
    if fs < 30e3 || offset_hz.abs() + 12.5e3 > fs / 2.0 {
        return Vec::new();
    }
    let (rate, freq, _) = crate::fm::discriminate(iq, fs, offset_hz, 8e3, 24e3);
    let mut out: Vec<Call> = Vec::new();
    for s in sequences(&freq, rate, &FORMATS) {
        let Some(call) = parse(s.format, &s.content, s.eos).map(|c| Call { at_s: s.at_s, ..c }) else { continue };
        if !out.iter().any(|c| Call { at_s: c.at_s, ..call.clone() } == *c && (c.at_s - call.at_s).abs() < 0.1) {
            out.push(call);
        }
    }
    out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    out
}

/// The sequences that begin with one of `formats` in the sound of a channel, each as often as a bit phase finds it.
pub(crate) fn sequences(freq: &[f32], rate: f64, formats: &[u8]) -> Vec<Sequence> {
    let spb = rate / BAUD;
    let len = spb.round() as usize;
    if freq.len() < 40 * len {
        return Vec::new();
    }
    // without the carrier's offset: the mean over four bits taken away
    let avg = 4 * len;
    let mut run = vec![0f64; freq.len() + 1];
    for (i, &v) in freq.iter().enumerate() {
        run[i + 1] = run[i] + v as f64;
    }
    let audio: Vec<f32> = (0..freq.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(avg / 2), (i + avg / 2).min(freq.len()));
            freq[i] - ((run[b] - run[a]) / (b - a) as f64) as f32
        })
        .collect();
    let (sb, sy) = (strength(&audio, rate, B_HZ, len), strength(&audio, rate, Y_HZ, len));
    let mut out: Vec<Sequence> = Vec::new();
    let phases = 8.min(len);
    for ph in 0..phases {
        let start = ph as f64 * spb / phases as f64;
        let bits: Vec<u8> = (0..)
            .map(|k| (start + k as f64 * spb).round() as usize)
            .take_while(|&i| i < sb.len())
            .map(|i| (sy[i] > sb[i]) as u8)
            .collect();
        let syms: Vec<Option<u8>> = (0..bits.len().saturating_sub(9)).map(|k| symbol_of(&bits[k..k + 10])).collect();
        let at = |k: usize| syms.get(k).copied().flatten();
        let mut p = 0;
        while p < syms.len() {
            let found = (0..6).filter(|&j| at(p + 20 * j) == Some(DX_PHASING)).count()
                + (0..8).filter(|&j| at(p + 20 * j + 10) == Some(111 - j as u8)).count();
            if found < 4 {
                p += 1;
                continue;
            }
            match read(&at, p, formats) {
                Some((s, end)) => {
                    out.push(Sequence { at_s: (start + p as f64 * spb) / rate, ..s });
                    p = end;
                }
                None => p += 1,
            }
        }
    }
    out
}

/// The sequence whose phasing starts at bit `p`, and the bit after it, when its error-check character agrees.
fn read(at: &impl Fn(usize) -> Option<u8>, p: usize, formats: &[u8]) -> Option<(Sequence, usize)> {
    let dx = |k: usize| at(p + 20 * k);
    let rx = |k: usize| at(p + 20 * k + 10);
    // a character is sent in the DX position, and again four characters later in the RX one
    let char_at = |d: usize| dx(d).or(rx(d + 2));
    // the format specifier, sent twice in each position: two copies that agree
    let copies = [dx(6), dx(7), rx(8), rx(9)];
    let format = formats.iter().copied().find(|f| copies.iter().filter(|c| **c == Some(*f)).count() >= 2)?;
    let mut content = Vec::new();
    let mut d = 8;
    let eos = loop {
        let c = char_at(d)?;
        if EOS.contains(&c) {
            break c;
        }
        content.push(c);
        d += 1;
        if content.len() > MAX_CHARS {
            return None;
        }
    };
    let ecc = dx(d + 1).or(rx(d + 3))?;
    let sum = content.iter().fold(format ^ eos, |a, &c| a ^ c);
    if sum != ecc {
        return None;
    }
    Some((Sequence { at_s: 0.0, format, content, eos }, p + 20 * (d + 4)))
}

/// For recognition: calls in a capture centred on `center_hz`, if there were any.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    let calls = scan(iq, fs, CHANNEL_HZ - center_hz);
    (!calls.is_empty()).then(|| Report { calls, seconds: iq.len() as f64 / fs })
}

// ---------- synthetic calls, for tests and the demo ----------

fn mmsi_chars(mmsi: &str) -> Vec<u8> {
    let d: Vec<u8> = format!("{mmsi:0<10}").bytes().map(|b| b - b'0').collect();
    d.chunks(2).map(|p| p[0] * 10 + p[1]).collect()
}

/// A routine call from one station to another, proposing a working channel.
pub fn individual(from: &str, to: &str, category: u8, telecommand: u8, ch: u16) -> Vec<u8> {
    let mut c = vec![120];
    c.extend(mmsi_chars(to));
    c.push(category);
    c.extend(mmsi_chars(from));
    c.extend([telecommand, NONE, 90, (ch / 100) as u8, (ch % 100) as u8, 117]);
    c
}

/// A call to all ships, with the channel to listen on.
pub fn all_ships(from: &str, category: u8, ch: u16) -> Vec<u8> {
    let mut c = vec![116, category];
    c.extend(mmsi_chars(from));
    c.extend([100, NONE, 90, (ch / 100) as u8, (ch % 100) as u8, 127]);
    c
}

/// The same on medium and short waves, with the frequency to listen on.
pub fn all_ships_hf(from: &str, category: u8, on: &[u8; 3]) -> Vec<u8> {
    let mut c = vec![116, category];
    c.extend(mmsi_chars(from));
    c.extend([109, NONE]);
    c.extend(on);
    c.extend([NONE, NONE, NONE, 127]);
    c
}

/// A call from one station to another on medium and short waves, with the frequencies proposed.
pub fn proposed(from: &str, to: &str, category: u8, telecommand: u8, on: &[[u8; 3]; 2]) -> Vec<u8> {
    let mut c = vec![120];
    c.extend(mmsi_chars(to));
    c.push(category);
    c.extend(mmsi_chars(from));
    c.extend([telecommand, NONE]);
    c.extend(on.iter().flatten());
    c.push(117);
    c
}

/// A test of the equipment, or the answer to one (`eos` 122).
pub fn test(from: &str, to: &str, eos: u8) -> Vec<u8> {
    let mut c = vec![120];
    c.extend(mmsi_chars(to));
    c.push(108);
    c.extend(mmsi_chars(from));
    c.push(118);
    c.extend([NONE; 7]);
    c.push(eos);
    c
}

/// A distress alert; `fix`: where in five characters and when in two, or as a radio without a GPS sends it.
pub fn distress(from: &str, nature: u8, fix: Option<[u8; 7]>) -> Vec<u8> {
    let mut c = vec![112];
    c.extend(mmsi_chars(from));
    c.push(nature);
    c.extend(fix.unwrap_or([99, 99, 99, 99, 99, 88, 88]));
    c.extend([100, 127]);
    c
}

/// What goes on the air for a call whose characters (the format specifier once, the rest, the end of sequence)
/// are `info`: the dot pattern, then DX and RX characters in turn, the error-check character last.
pub fn transmission(info: &[u8]) -> Vec<u8> {
    let (format, eos) = (info[0], info[info.len() - 1]);
    let ecc = info.iter().fold(0, |a, &c| a ^ c);
    let mut dx = vec![DX_PHASING; 6];
    dx.extend([format, format]);
    dx.extend(&info[1..info.len() - 1]);
    dx.extend([eos, ecc, eos, eos]);
    let mut bits: Vec<u8> = (0..20).map(|i| (i % 2) as u8).collect();
    for k in 0..dx.len() {
        bits.extend(bits_of(dx[k]));
        bits.extend(bits_of(if k < 8 { 111 - k as u8 } else { dx[k - 2] }));
    }
    bits
}

/// The bits as FM on the air: tones at 1200 bit/s in continuous phase, the higher one 4 dB stronger as the
/// pre-emphasis leaves it, ±3 kHz at most, `rate` times the nominal bit rate.
pub fn modulate(bits: &[u8], fs: f64, offset_hz: f64, rate: f64, amp: f32) -> Vec<Complex32> {
    let spb = fs / (BAUD * rate);
    let (mut tone, mut ph) = (0f64, 0f64);
    (0..(bits.len() as f64 * spb) as usize)
        .map(|i| {
            let b = bits[((i as f64 / spb) as usize).min(bits.len() - 1)];
            let (f, a) = if b == 0 { (B_HZ, 1.0) } else { (Y_HZ, 0.63) };
            tone += 2.0 * std::f64::consts::PI * f / fs;
            ph += 2.0 * std::f64::consts::PI * (offset_hz + 3000.0 * a * tone.sin()) / fs;
            Complex32::from_polar(amp, ph as f32)
        })
        .collect()
}

/// The demo's calls: the ferry calls the yacht to channel 72 every 20 s, at 5, 25…, and the coast station has a
/// safety announcement for all ships on channel 16 a minute, at 13, 73…; the numbers are the AIS demo's.
pub fn add_demo(x: &mut [Complex32], fs: f64, offset_hz: f64, t0: f64) {
    if offset_hz.abs() + 10e3 > fs / 2.0 {
        return;
    }
    let calls = [
        (5.0, 20.0, individual("261999901", "211999902", 100, 100, 72)),
        (13.0, 60.0, all_ships("002619999", 108, 16)),
    ];
    for (first, every, info) in calls {
        let packet = modulate(&transmission(&info), fs, offset_hz, 1.0, 0.35);
        let mut at = first + ((t0 - first) / every).ceil() * every;
        while at < t0 + x.len() as f64 / fs {
            for (o, v) in x.iter_mut().skip(((at - t0) * fs) as usize).zip(&packet) {
                *o += *v;
            }
            at += every;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::{Rng, drift};

    fn on_air(info: &[u8], fs: f64, offset_hz: f64, snr_db: f32, ppm: f64, seed: u64) -> Vec<Complex32> {
        let mut x = vec![Complex32::default(); (0.15 * fs) as usize];
        x.extend(modulate(&transmission(info), fs, offset_hz, 1.0 + 2e-5, 1.0));
        x.extend(vec![Complex32::default(); (0.1 * fs) as usize]);
        let mut x = drift(&x, ppm);
        // the noise in the channel's 16 kHz
        let sigma = (fs / 16e3).sqrt() as f32 * 10f32.powf(-snr_db / 20.0) / std::f32::consts::SQRT_2;
        let mut r = Rng(seed);
        for v in &mut x {
            *v += Complex32::new(r.gauss() * sigma, r.gauss() * sigma);
        }
        x
    }

    #[test]
    fn the_code_counts_the_zeros() {
        // M.493, table A1-1: symbol 0 is BBBBBBBYYY and symbol 1 YBBBBBBYYB
        assert_eq!(bits_of(0), [0, 0, 0, 0, 0, 0, 0, 1, 1, 1]);
        assert_eq!(bits_of(1), [1, 0, 0, 0, 0, 0, 0, 1, 1, 0]);
        for s in 0..128 {
            assert_eq!(symbol_of(&bits_of(s)), Some(s));
            let mut b = bits_of(s);
            b[3] ^= 1;
            assert_eq!(symbol_of(&b), None);
        }
    }

    #[test]
    fn an_individual_call_is_read_through_noise_offset_and_drift() {
        let fs = 240e3;
        let x = on_air(&individual("261999901", "211999902", 100, 100, 72), fs, 31e3, 14.0, 20.0, 3);
        let calls = scan(&x, fs, 33e3);
        assert_eq!(calls.len(), 1, "{calls:?}");
        let c = &calls[0];
        assert_eq!((c.format, c.category, c.from.as_str(), c.to.as_deref()), (120, Some(100), "261999901", Some("211999902")));
        assert_eq!((c.telecommand, c.channel, c.eos), (Some(100), Some(72), 117));
        // the phasing comes after 20 bits of dot pattern
        assert!((c.at_s - 0.15 - 20.0 / BAUD).abs() < 0.003, "{}", c.at_s);
    }

    #[test]
    fn a_distress_alert_and_a_safety_call() {
        let fs = 96e3;
        let mut x = on_air(&distress("538999903", 101, None), fs, -2e3, 12.0, -15.0, 5);
        x.extend(on_air(&all_ships("002619999", 108, 16), fs, -2e3, 12.0, -15.0, 6));
        let calls = scan(&x, fs, 0.0);
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!((calls[0].format, calls[0].from.as_str(), calls[0].nature, calls[0].category), (112, "538999903", Some(101), None));
        assert_eq!((calls[0].lat, calls[0].lon, calls[0].utc.as_deref()), (None, None, None));
        assert_eq!((calls[1].format, calls[1].category, calls[1].from.as_str(), calls[1].channel), (116, Some(108), "002619999", Some(16)));
    }

    #[test]
    fn where_and_when_a_ship_is_in_distress() {
        // 10°30′ S, 120°15′ W at 14:05 (3 10 30 120 15, 14 05), in the alert and in a coast station's acknowledgement
        let fix = [31, 3, 1, 20, 15, 14, 5];
        let fs = 96e3;
        let mut ack = vec![116, 112];
        ack.extend(mmsi_chars("002619999"));
        ack.push(110);
        ack.extend(mmsi_chars("538999903"));
        ack.push(101);
        ack.extend(fix);
        ack.extend([100, 127]);
        let mut x = on_air(&distress("538999903", 101, Some(fix)), fs, 1e3, 12.0, 10.0, 7);
        x.extend(on_air(&ack, fs, 1e3, 12.0, 10.0, 8));
        let calls = scan(&x, fs, 0.0);
        assert_eq!(calls.len(), 2, "{calls:?}");
        for c in &calls {
            assert_eq!((c.nature, c.lat, c.lon, c.utc.as_deref()), (Some(101), Some(-10.5), Some(-120.25), Some("14:05")), "{c:?}");
        }
        assert_eq!((calls[1].from.as_str(), calls[1].distress_of.as_deref()), ("002619999", Some("538999903")));
        // north-east, then no such quadrant and no such minute
        assert_eq!(place(&[1, 3, 0, 0, 0]), Some((10.5, 0.0)));
        assert_eq!(place(&[41, 3, 1, 20, 15]), None);
        assert_eq!(place(&[31, 6, 1, 20, 15]), None);
    }

    #[test]
    fn a_broken_error_check_or_noise_gives_nothing() {
        let fs = 96e3;
        let mut bits = transmission(&individual("261999901", "211999902", 100, 100, 72));
        // the error-check character, last in the RX position and three pairs earlier in the DX one, off by one bit
        let n = bits.len();
        let wrong = symbol_of(&bits[n - 10..]).unwrap() ^ 1;
        bits[n - 10..].copy_from_slice(&bits_of(wrong));
        bits[n - 60..n - 50].copy_from_slice(&bits_of(wrong));
        let mut x = vec![Complex32::default(); (0.1 * fs) as usize];
        x.extend(modulate(&bits, fs, 0.0, 1.0, 1.0));
        assert!(scan(&x, fs, 0.0).is_empty());
        let mut r = Rng(9);
        let noise: Vec<Complex32> = (0..fs as usize).map(|_| Complex32::new(r.gauss(), r.gauss())).collect();
        assert!(scan(&noise, fs, 0.0).is_empty());
    }
}
