//! Radio amateurs in FT8, FT4, JS8 and WSPR, all at once: the channels of each that a stream holds, and who was heard in them.

use std::f64::consts::TAU;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::narrow::Part;
use crate::{ft8, ft8_message, js8, wspr, wspr_message};

/// Who was heard. Times in seconds of the stream.
#[derive(Clone, Debug, Serialize)]
pub struct Station {
    pub call: String,
    /// "ft8", "ft4", "js8" or "wspr".
    pub mode: &'static str,
    /// Where its mode is on the band.
    pub dial_hz: f64,
    /// The last strength, against the noise in 2500 Hz.
    pub db: f32,
    /// Where it says it is: a square of 2° by 1°, or a smaller one.
    pub locator: Option<String>,
    /// The power it says it has, dBm. Only in WSPR.
    pub power_dbm: Option<i32>,
    /// The last message in FT8, FT4 or JS8.
    pub text: Option<String>,
    /// Transmissions heard.
    pub count: u32,
    pub first_s: f64,
    pub last_s: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// The last heard at the end.
    pub stations: Vec<Station>,
    /// Transmissions read, those that don't say who sends them too.
    pub read: u32,
}

/// More stations than this are not kept: they are the app's by then.
const MOST: usize = 300;
/// Pieces of work a second of the stream: more than the busiest band has. There is a limit so that a stream isn't held up
/// by many at once.
const STEPS_PER_S: f64 = 150.0;

/// Channels near each other.
struct Band {
    part: Part,
    /// Those of FT4 and JS8 too.
    ft8: Vec<ft8::Channel>,
    wspr: Vec<wspr::Channel>,
}

/// Further apart than on any band.
const APART_HZ: f64 = 400e3;

impl Band {
    fn all(fs: f64, center_hz: f64) -> Vec<Self> {
        let modes = || [&ft8::FT8, &ft8::FT4].into_iter().chain(&js8::JS8);
        let mut dials: Vec<f64> = modes().flat_map(|m| m.dials_hz).copied().filter(|&d| ft8::Channel::fits(fs, center_hz, d)).collect();
        dials.extend(wspr::DIALS_HZ.into_iter().filter(|&d| wspr::Channel::fits(fs, center_hz, d)));
        dials.sort_by(f64::total_cmp);
        let near = dials.chunk_by(|a, b| b - a < APART_HZ);
        near.map(|dials| {
            let part = Part::new(fs, center_hz, (dials[0], dials[dials.len() - 1] + 3e3));
            let (fs, center_hz) = (part.fs, part.center_hz);
            let here = |d: &f64| dials.contains(d);
            Self {
                ft8: modes().flat_map(|m| m.dials_hz.iter().filter(|d| here(d)).map(move |&d| ft8::Channel::new(m, fs, center_hz, d))).collect(),
                wspr: wspr::DIALS_HZ.into_iter().filter(here).map(|d| wspr::Channel::new(fs, center_hz, d)).collect(),
                part,
            }
        })
        .collect()
    }
}

pub struct Listener {
    fs: f64,
    samples: u64,
    bands: Vec<Band>,
    names: ft8_message::Calls,
    talks: js8::Talks,
    beacons: wspr_message::Calls,
    steps: f64,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self {
            fs,
            samples: 0,
            bands: Band::all(fs, center_hz),
            names: Default::default(),
            talks: Default::default(),
            beacons: Default::default(),
            steps: 0.0,
            summary: Summary::default(),
        }
    }

    /// The computer's clock: the next even minute, when the beacons' two minutes begin, is `s` seconds after the beginning
    /// of the stream. They are read sooner so, and just as well with a clock that is wrong.
    pub fn even_minute_in(&mut self, s: f64) {
        self.bands.iter_mut().flat_map(|b| &mut b.wspr).for_each(|c| c.due(s + 1.0));
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    /// New samples; returns how many transmissions were read in them.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        self.steps = self.steps.fract() + iq.len() as f64 / self.fs * STEPS_PER_S;
        let steps = self.steps as usize;
        let (mut said, mut seen) = (Vec::new(), Vec::new());
        for b in &mut self.bands {
            let iq = b.part.push(iq);
            b.ft8.iter_mut().for_each(|c| c.push(&iq, steps, &mut self.names, &mut said));
            b.wspr.iter_mut().for_each(|c| c.push(&iq, steps, &mut self.beacons, &mut seen));
        }
        let read = said.len() + seen.len();
        self.summary.read += read as u32;
        for mut d in said {
            self.talks.follow(&mut d);
            let Some(call) = d.message.from else { continue };
            self.heard(Station {
                call, mode: d.mode.name, dial_hz: d.dial_hz, db: d.db, locator: d.message.locator, power_dbm: None, text: Some(d.message.text), count: 1, first_s: d.at_s, last_s: d.at_s,
            });
        }
        for d in seen {
            let Some(call) = d.report.call else { continue };
            self.heard(Station {
                call, mode: "wspr", dial_hz: d.dial_hz, db: d.db, locator: d.report.locator, power_dbm: Some(d.report.power), text: None, count: 1, first_s: d.at_s, last_s: d.at_s,
            });
        }
        read
    }

    fn heard(&mut self, mut now: Station) {
        let all = &mut self.summary.stations;
        if let Some(i) = all.iter().position(|s| s.call == now.call && s.mode == now.mode && s.dial_hz == now.dial_hz) {
            let old = all.remove(i);
            // most messages have no place in them, and one of six characters comes after one of four or the other way round
            let closer = |l: &Option<String>| l.as_ref().map_or(0, String::len);
            let moved = old.locator.as_ref().zip(now.locator.as_ref()).is_some_and(|(a, b)| a[..4] != b[..4]);
            if !moved && closer(&old.locator) > closer(&now.locator) {
                now.locator = old.locator;
            }
            now.count += old.count;
            now.first_s = old.first_s.min(now.first_s);
        } else if all.len() >= MOST {
            all.remove(0);
        }
        all.push(now);
    }
}

/// Where the demo's receiver is tuned.
pub const DEMO_HZ: f64 = 14.085e6;

/// Contacts of the demo: who calls, who answers, their places, their frequencies above the dial and strengths. The call
/// signs are made up: those that end in a Q code aren't given to anybody.
type Contact = ([&'static str; 2], [&'static str; 2], [f64; 2], [f64; 2]);
const CONTACTS: [Contact; 6] = [
    (["DL5QRP", "JA1QSO"], ["JO62", "PM95"], [812.0, 815.5], [-6.0, -14.0]),
    (["W1QTH", "EA8QRX"], ["FN42", "IL18"], [1204.0, 1240.0], [-11.0, -3.0]),
    (["PY2QSB", "VK3QRN"], ["GG66", "QF22"], [1533.0, 1533.0], [-15.0, -17.0]),
    (["ZS6QRT", "SM0QSY"], ["KG33", "JO89"], [1871.0, 640.0], [-12.0, -9.0]),
    (["VU2QTC", "G4QRO"], ["MK83", "IO91"], [2210.0, 2212.0], [-16.0, -5.0]),
    (["4X1QRL", "LU4QSL"], ["KM72", "GF05"], [455.0, 2604.0], [-10.0, -18.0]),
];
const CONTEST: [Contact; 2] = [
    (["LZ1QRX", "K5QSB"], ["KN12", "EM12"], [1120.0, 1320.0], [-4.0, -12.0]),
    (["CT1QTH", "9A2QRL"], ["IM58", "JN75"], [1790.0, 1790.0], [-8.0, -7.0]),
];
const BEACONS: [(&str, f64, f64); 4] = [("VE3QRG FN03 23", 1432.0, -22.0), ("ZL1QSK RF73 37", 1487.0, -27.0), ("OH2QRV KP20 20", 1521.0, -19.0), ("TF3QTR HP94 30", 1566.0, -24.0)];

/// Two that chat in JS8.
const CHAT: [(&str, &str, f64, f64); 2] = [("F5QTR", "JN18", 1180.0, -9.0), ("PA3QRM", "JO22", 1735.0, -13.0)];

/// What one sends in a slot of the chat, which begins again after eight.
fn chat(who: usize, slot: usize) -> Option<Vec<u8>> {
    let ((a, place, ..), (b, ..)) = (CHAT[who], CHAT[1 - who]);
    match (who, slot % 8) {
        (0, 0) | (1, 2) => js8::call(a, None, place),
        (1, 1) | (0, 3) => js8::to(a, b, " HEARTBEAT SNR", Some(CHAT[1 - who].3 as i32), true),
        (1, 4) => js8::to(a, "@ALLCALL", "", None, false),
        (1, k @ 5..) => js8::text("5 WATTS AND A WIRE IN A TREE").into_iter().nth(k - 5),
        _ => None,
    }
}

/// What the demo hears in the `seconds` from `start_s` on: contacts in FT8 and FT4, each from the call to the goodbye and
/// then again, a chat in JS8 and four beacons.
pub fn demo(start_s: f64, seconds: f64, fs: f64) -> Vec<Complex32> {
    let mut g = crate::voice::Lcg(start_s as u64 + 1);
    let noise = 0.06;
    let mut out: Vec<Complex32> = (0..(seconds * fs) as usize).map(|_| Complex32::new(noise * g.next(), noise * g.next())).collect();
    // either part of it is even from −0.5 to 0.5, a twelfth on average when squared
    let floor = noise as f64 * noise as f64 / 6.0 * 2500.0 / fs;
    let strength = |db: f64| (floor * 10f64.powf(db / 10.0)).sqrt() as f32;
    let mut add = |begins: f64, symbols: &[u8], symbol_s: f64, hz: f64, db: f64| {
        // a tone goes round a whole number of times more than another in a symbol, so each begins where the last ended
        let from = ((begins - start_s) * fs).max(0.0) as usize;
        for (i, o) in out.iter_mut().enumerate().skip(from) {
            let t = start_s + i as f64 / fs - begins;
            let Some(&s) = symbols.get((t / symbol_s) as usize) else { break };
            *o += Complex32::from_polar(strength(db), (TAU * ((hz - DEMO_HZ) * t + s as f64 * (t / symbol_s).fract()) % TAU) as f32);
        }
    };
    let near = |every: f64| (start_s / every).floor() as i64 - 1..=((start_s + seconds) / every) as i64;
    for (mode, contacts, every, symbol_s, dial_hz) in [(&ft8::FT8, &CONTACTS[..], 15.0, 0.16, 14.074e6), (&ft8::FT4, &CONTEST[..], 7.5, 0.048, 14.08e6)] {
        for slot in near(every).filter(|s| *s >= 0) {
            for (k, (calls, places, hz, db)) in contacts.iter().enumerate() {
                // one begins later than the other, and a pause comes after each
                let at = (slot as usize + 3 * k) % 8;
                let ([a, b], who) = (calls, at % 2);
                let text = match at {
                    0 => format!("CQ {a} {}", places[0]),
                    1 => format!("{a} {b} {}", places[1]),
                    2 => format!("{b} {a} {:+03}", db[1]),
                    3 => format!("{a} {b} R{:+03}", db[0]),
                    4 => format!("{b} {a} RR73"),
                    5 => format!("{a} {b} 73"),
                    _ => continue,
                };
                let bits = ft8_message::write(&text).unwrap();
                add(slot as f64 * every + 0.5, &ft8::tones(mode, &bits), symbol_s, dial_hz + hz[who], db[who]);
            }
        }
    }
    for slot in near(15.0).filter(|s| *s >= 0) {
        for (k, (.., hz, db)) in CHAT.into_iter().enumerate() {
            if let Some(bits) = chat(k, slot as usize) {
                add(slot as f64 * 15.0 + 0.5, &ft8::tones(&js8::JS8[0], &bits), 0.16, 14.078e6 + hz, db);
            }
        }
    }
    for slot in near(120.0).filter(|s| *s >= 0) {
        for (text, hz, db) in BEACONS {
            add(slot as f64 * 120.0 + 1.0, &wspr_message::symbols(wspr_message::write(text).unwrap()), 8192.0 / 12_000.0, 14.0956e6 + hz, db);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_is_a_band_at_night() {
        let fs = 48e3;
        let mut l = Listener::new(fs, DEMO_HZ);
        assert_eq!(l.bands.iter().map(|b| (b.ft8.len(), b.wspr.len())).collect::<Vec<_>>(), [(6, 1)]);
        (0..124).for_each(|s| {
            l.push(&demo(s as f64, 1.0, fs));
        });
        let of = |call: &str| l.summary.stations.iter().find(|s| s.call == call).unwrap_or_else(|| panic!("{call}"));
        for ((calls, places, _, db), mode, dial_hz) in CONTACTS.map(|c| (c, "ft8", 14.074e6)).into_iter().chain(CONTEST.map(|c| (c, "ft4", 14.08e6))) {
            for k in 0..2 {
                let s = of(calls[k]);
                assert_eq!((s.mode, s.locator.as_deref(), s.dial_hz), (mode, Some(places[k]), dial_hz), "{s:?}");
                assert!(s.count > 1 && s.text.as_ref().unwrap().contains(calls[k]) && (s.db as f64 - db[k]).abs() < 3.0, "{s:?}");
            }
        }
        for (text, _, db) in BEACONS {
            let mut words = text.split(' ');
            let s = of(words.next().unwrap());
            assert_eq!((s.mode, s.locator.as_deref(), s.power_dbm), ("wspr", words.next(), words.next().unwrap().parse().ok()));
            assert!((s.db as f64 - db).abs() < 3.0 && s.count == 1 && (s.last_s - 1.0).abs() < 0.2, "{s:?}");
        }
        for (k, (call, place, _, db)) in CHAT.into_iter().enumerate() {
            let s = of(call);
            assert_eq!((s.mode, s.locator.as_deref(), s.dial_hz), ("js8", Some(place), 14.078e6), "{s:?}");
            assert!((s.db as f64 - db).abs() < 3.0 && s.text.as_ref().unwrap().contains(["SNR", "5 WATTS AND A WIRE IN A TREE"][k]), "{s:?}");
        }
        assert_eq!(l.summary.stations.len(), 22, "{:#?}", l.summary.stations);
    }

    #[test]
    fn a_clock_brings_the_beacons_before_the_turn_is_over() {
        let fs = 48e3;
        // whenever the stream began
        for ahead in [0.6, 4.1, 7.0] {
            let mut l = Listener::new(fs, DEMO_HZ);
            l.even_minute_in(ahead);
            (0..118 + ahead as u32).for_each(|s| {
                l.push(&demo(120.0 - ahead + s as f64, 1.0, fs));
            });
            assert_eq!(l.summary.stations.iter().filter(|s| s.mode == "wspr").count(), BEACONS.len(), "{ahead}");
        }
    }
}
